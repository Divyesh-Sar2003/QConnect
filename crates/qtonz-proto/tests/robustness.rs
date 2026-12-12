//! Hostile-input tests for the two parsers that read bytes from the network before
//! anything is authenticated: discovery datagrams (QDP) and control frames.
//!
//! Anything on the LAN can send these bytes. Whatever arrives, the parsers must return
//! (a value or an error): no panic, no hang, and no buffer larger than the limits.
//!
//! The input is generated from fixed seeds, so a failure reproduces exactly. Set
//! `QTONZ_FUZZ_ITERS` to run more rounds (default 200 000 per test).

use bytes::BytesMut;
use qtonz_proto::discovery::{Announce, Probe, QdpPacket, Relay};
use qtonz_proto::frames::{Frame, FrameCodec, FrameType};
use qtonz_proto::{cbor, DeviceId, EmployeeId, OrgId, ProtoError};
use qtonz_proto::{MAX_CONTROL_FRAME, PROTOCOL_VERSION, QDP_MAX_PACKET};
use tokio_util::codec::{Decoder, Encoder};

/// xorshift64*: small, deterministic, good enough to drive mutations.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

fn iterations() -> usize {
    std::env::var("QTONZ_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200_000)
}

fn announce() -> Announce {
    Announce {
        org_id: OrgId::from_bytes([1; 32]),
        device_id: DeviceId::from_bytes([2; 32]),
        pubkey: vec![5u8; 32],
        employee_id: Some(EmployeeId::new("QT-0042")),
        display_name: "Asha Patel (Development)".into(),
        msg_port: 37021,
        file_port: 37022,
        proto_version: PROTOCOL_VERSION,
        boot_id: 0xDEAD_BEEF,
        ts_ms: 1_730_000_000_000,
        nonce: 77,
        sig: vec![9u8; 64],
    }
}

fn valid_datagrams() -> Vec<Vec<u8>> {
    let a = announce();
    vec![
        QdpPacket::Announce(a.clone()).encode().unwrap(),
        QdpPacket::AnnounceReply(a.clone()).encode().unwrap(),
        QdpPacket::Probe(Probe {
            org_id: a.org_id,
            device_id: a.device_id,
            pubkey: a.pubkey.clone(),
            msg_port: 37021,
            nonce: 5,
            sig: vec![3u8; 64],
        })
        .encode()
        .unwrap(),
        QdpPacket::Relay(Relay {
            org_id: a.org_id,
            relayed_by: DeviceId::from_bytes([3; 32]),
            origin_ip: std::net::Ipv4Addr::new(192, 168, 40, 7),
            inner: a,
        })
        .encode()
        .unwrap(),
    ]
}

/// Change a valid input a little: flip bits, overwrite, cut, insert, repeat.
fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut v = input.to_vec();
    for _ in 0..1 + rng.below(4) {
        if v.is_empty() {
            let n = 1 + rng.below(8);
            v = rng.bytes(n);
            continue;
        }
        let i = rng.below(v.len());
        match rng.below(7) {
            0 => v[i] ^= 1 << rng.below(8),
            1 => v[i] = rng.next() as u8,
            2 => v.truncate(i),
            3 => {
                let n = 1 + rng.below(16);
                let extra = rng.bytes(n);
                v.splice(i..i, extra);
            }
            4 => {
                // A length or count field pushed to an extreme.
                v[i] = [0x00, 0x7f, 0x80, 0xff, 0x9f, 0xbf, 0x5b, 0x7b][rng.below(8)];
            }
            5 => {
                let end = (i + 1 + rng.below(32)).min(v.len());
                let chunk = v[i..end].to_vec();
                v.splice(i..i, chunk);
            }
            _ => {
                let end = (i + 1 + rng.below(8)).min(v.len());
                v.drain(i..end);
            }
        }
    }
    v
}

#[test]
fn qdp_decoder_survives_random_datagrams() {
    let mut rng = Rng(0x5170_4E5A_0001);
    let mut accepted = 0usize;
    for _ in 0..iterations() {
        let len = rng.below(QDP_MAX_PACKET + 64);
        let mut buf = rng.bytes(len);
        // Half the time give it a plausible header so the body parser is reached.
        if rng.below(2) == 0 && buf.len() >= 8 {
            buf[..3].copy_from_slice(b"QDP");
            buf[3] = 1;
            buf[4] = 1 + (rng.below(4) as u8);
        }
        if QdpPacket::decode(&buf).is_ok() {
            accepted += 1;
        }
    }
    // Random bytes essentially never form a full announce; this only has to finish.
    assert!(accepted < 10, "{accepted} random datagrams parsed");
}

#[test]
fn qdp_decoder_survives_mutated_valid_datagrams() {
    let seeds = valid_datagrams();
    let mut rng = Rng(0x5170_4E5A_0002);
    let (mut ok, mut rejected) = (0usize, 0usize);
    for _ in 0..iterations() {
        let base = &seeds[rng.below(seeds.len())];
        let input = mutate(&mut rng, base);
        match QdpPacket::decode(&input) {
            Ok(pkt) => {
                ok += 1;
                // What parsed must itself be encodable or be refused cleanly, and
                // must never exceed the datagram limit when it is.
                if let Ok(bytes) = pkt.encode() {
                    assert!(bytes.len() <= QDP_MAX_PACKET);
                }
            }
            Err(_) => rejected += 1,
        }
    }
    assert!(rejected > 0, "mutations were never rejected");
    assert!(
        ok > 0,
        "mutations were never accepted (the mutator is too harsh)"
    );
}

#[test]
fn qdp_decoder_refuses_oversized_datagrams() {
    let mut big = valid_datagrams().remove(0);
    big.resize(QDP_MAX_PACKET + 1, 0);
    assert!(matches!(
        QdpPacket::decode(&big),
        Err(ProtoError::PacketTooLarge { .. })
    ));
}

/// Feed a byte stream to the frame decoder the way a socket would: in pieces.
fn drain(codec: &mut FrameCodec, stream: &[u8], rng: &mut Rng) -> (usize, bool) {
    let mut buf = BytesMut::new();
    let mut frames = 0usize;
    let mut pos = 0usize;
    while pos < stream.len() {
        let take = (1 + rng.below(700)).min(stream.len() - pos);
        buf.extend_from_slice(&stream[pos..pos + take]);
        pos += take;
        loop {
            match codec.decode(&mut buf) {
                Ok(Some(f)) => {
                    assert!(f.payload.len() <= MAX_CONTROL_FRAME);
                    frames += 1;
                }
                Ok(None) => break,
                // A connection is closed on the first bad frame.
                Err(_) => return (frames, true),
            }
        }
        // The decoder never asks for more room than one maximum frame.
        assert!(buf.capacity() <= 2 * (MAX_CONTROL_FRAME + 5) + 4096);
    }
    (frames, false)
}

#[test]
fn frame_decoder_survives_random_streams() {
    let mut rng = Rng(0x5170_4E5A_0003);
    let rounds = (iterations() / 20).max(1_000);
    let mut closed = 0usize;
    for _ in 0..rounds {
        let stream_len = rng.below(4096);
        let mut stream = rng.bytes(stream_len);
        // Often start with a small, plausible length so type and payload are reached.
        if rng.below(3) != 0 && stream.len() >= 5 {
            let len = (1 + rng.below(300)) as u32;
            stream[..4].copy_from_slice(&len.to_be_bytes());
        }
        let mut codec = FrameCodec::control();
        if drain(&mut codec, &stream, &mut rng).1 {
            closed += 1;
        }
    }
    assert!(closed > 0, "random streams were never refused");
}

#[test]
fn frame_decoder_survives_mutated_valid_streams() {
    let a = announce();
    let mut codec = FrameCodec::control();
    let mut valid = BytesMut::new();
    for ty in [FrameType::Ping, FrameType::Peers, FrameType::Hello] {
        codec
            .encode(Frame::new(ty, &a).unwrap(), &mut valid)
            .unwrap();
    }
    codec
        .encode(Frame::empty(FrameType::Bye), &mut valid)
        .unwrap();

    let mut rng = Rng(0x5170_4E5A_0004);
    let rounds = (iterations() / 10).max(1_000);
    let mut total = 0usize;
    for _ in 0..rounds {
        let input = mutate(&mut rng, &valid);
        let mut codec = FrameCodec::control();
        total += drain(&mut codec, &input, &mut rng).0;
    }
    assert!(total > 0, "no frame survived mutation");
}

#[test]
fn frame_decoder_refuses_a_huge_length_without_allocating() {
    let mut codec = FrameCodec::control();
    let mut buf = BytesMut::from(&[0xff, 0xff, 0xff, 0xff, 0x01][..]);
    let before = buf.capacity();
    assert!(matches!(
        codec.decode(&mut buf),
        Err(ProtoError::FrameTooLarge { .. })
    ));
    assert!(buf.capacity() <= before.max(64));
}

/// The intake rate limit counts the events in a batch without decoding them.
#[test]
fn events_in_a_batch_are_counted_without_decoding_them() {
    use qtonz_proto::events::{Event, EventKind};
    use qtonz_proto::sync::EventsBatch;
    use qtonz_proto::{ConversationId, EventId};

    let event = |seq: u64| Event {
        id: EventId::new(),
        conversation_id: ConversationId::new(),
        author_device: DeviceId::from_bytes([7; 32]),
        author_employee: EmployeeId::new("QT-0042"),
        seq,
        lamport: seq,
        created_ms: 1_730_000_000_000,
        kind: EventKind::MessageCreated,
        body: vec![1, 2, 3],
        signature: vec![9u8; 64],
    };
    for n in [0u64, 1, 3, 250] {
        let batch = EventsBatch {
            events: (1..=n).map(event).collect(),
        };
        let bytes = cbor::encode(&batch).unwrap();
        assert_eq!(EventsBatch::count(&bytes), n as u32);
    }
    // Anything that is not a batch counts as nothing, and never panics.
    assert_eq!(EventsBatch::count(&[]), 0);
    assert_eq!(EventsBatch::count(&[0xff, 0x00, 0x9f]), 0);
    assert_eq!(EventsBatch::count(&cbor::encode(&announce()).unwrap()), 0);
}

/// Mixed versions (doc 08, module E2). This build does not decode an event whose kind
/// it does not know, and the failure takes the whole batch with it, including the
/// events it does know. The receiver then sends no acknowledgement, so the sender
/// keeps everything queued: nothing is lost, but nothing in that batch arrives either.
/// This test pins that behaviour; it is why the first new event kind (the broadcast
/// modules) must come with a protocol version change.
#[test]
fn a_batch_with_an_unknown_event_kind_is_refused_whole() {
    use qtonz_proto::events::{Event, EventKind};
    use qtonz_proto::sync::EventsBatch;
    use qtonz_proto::{ConversationId, EventId};
    use serde::Serialize;

    /// The event envelope as a newer build would write it, with a free kind number.
    #[derive(Serialize)]
    struct FutureEvent {
        id: EventId,
        conversation_id: ConversationId,
        author_device: DeviceId,
        author_employee: EmployeeId,
        seq: u64,
        lamport: u64,
        created_ms: u64,
        kind: u16,
        #[serde(with = "serde_bytes")]
        body: Vec<u8>,
        #[serde(with = "serde_bytes")]
        signature: Vec<u8>,
    }
    #[derive(Serialize)]
    struct FutureBatch {
        events: Vec<FutureEvent>,
    }
    let event = |seq: u64, kind: u16| FutureEvent {
        id: EventId::new(),
        conversation_id: ConversationId::new(),
        author_device: DeviceId::from_bytes([7; 32]),
        author_employee: EmployeeId::new("QT-0042"),
        seq,
        lamport: seq,
        created_ms: 1_730_000_000_000,
        kind,
        body: vec![1, 2, 3],
        signature: vec![9u8; 64],
    };

    // The mirror struct encodes exactly like the real one.
    let known = cbor::encode(&FutureBatch {
        events: vec![event(1, 1), event(2, 6)],
    })
    .unwrap();
    let decoded: EventsBatch = cbor::decode(&known).unwrap();
    assert_eq!(decoded.events.len(), 2);
    assert_eq!(decoded.events[0].kind, EventKind::MessageCreated);
    assert_eq!(cbor::encode(&decoded).unwrap(), known);
    let _: &Event = &decoded.events[1];

    // Kind 30 (`BroadcastCreated`) was exactly this case for a version 1 build; it
    // is known since protocol version 2.
    assert_eq!(EventKind::from_u16(30), Some(EventKind::BroadcastCreated));
    assert_eq!(EventKind::from_u16(31), Some(EventKind::ChannelCreated));
    const { assert!(PROTOCOL_VERSION >= 3) };
    // Kind 9 (`FileResponse`) likewise for a version 4 build: version 5.
    assert_eq!(EventKind::from_u16(9), Some(EventKind::FileResponse));
    assert!(!EventKind::FileResponse.is_local_only());
    const { assert!(PROTOCOL_VERSION >= 5) };
    {
        use qtonz_proto::events::{FileResponse, FileResponseStatus};
        let body = FileResponse {
            message_id: EventId::new(),
            attachment_id: qtonz_proto::ContentHash::digest(b"file"),
            status: FileResponseStatus::Completed,
        };
        let bytes = cbor::encode(&body).unwrap();
        assert_eq!(cbor::decode::<FileResponse>(&bytes).unwrap(), body);
        // A status this build does not know is not read as one it does.
        #[derive(Serialize)]
        struct Future {
            message_id: EventId,
            attachment_id: qtonz_proto::ContentHash,
            status: u8,
        }
        let unknown = cbor::encode(&Future {
            message_id: body.message_id,
            attachment_id: body.attachment_id,
            status: 99,
        })
        .unwrap();
        assert!(cbor::decode::<FileResponse>(&unknown).is_err());
    }
    // One event of a kind that is still free, between two known ones.
    assert!(EventKind::from_u16(40).is_none());
    let mixed = cbor::encode(&FutureBatch {
        events: vec![event(1, 1), event(2, 40), event(3, 1)],
    })
    .unwrap();
    assert!(cbor::decode::<EventsBatch>(&mixed).is_err());
    // The rate limiter still sees three events, so a flood of them is still slowed.
    assert_eq!(EventsBatch::count(&mixed), 3);
}

/// Frame payloads are CBOR. Decoding hostile CBOR into each message type must return.
#[test]
fn payload_decoding_survives_hostile_cbor() {
    use qtonz_proto::{diag, enroll, ephemeral, events, file, hello, peers, policy, sync};

    let seeds: Vec<Vec<u8>> = vec![
        cbor::encode(&announce()).unwrap(),
        cbor::encode(&hello::Ping {
            seq: 1,
            presence: hello::Presence::Online,
            now_ms: 2,
        })
        .unwrap(),
        // Deeply nested arrays and an indefinite-length map: classic parser stressors.
        vec![0x81; 400],
        vec![0x9f; 400],
        {
            let mut v = vec![0xbf];
            v.extend(std::iter::repeat_n([0x61, 0x61, 0x01], 100).flatten());
            v
        },
        // A byte string that claims 4 GiB.
        vec![0x5a, 0xff, 0xff, 0xff, 0xff, 0x00],
    ];

    macro_rules! try_all {
        ($bytes:expr, $($t:ty),+ $(,)?) => {
            $( let _ = cbor::decode::<$t>($bytes); )+
        };
    }

    let mut rng = Rng(0x5170_4E5A_0005);
    let rounds = (iterations() / 10).max(1_000);
    for i in 0..rounds {
        let input = if i % 3 == 0 {
            let len = rng.below(600);
            rng.bytes(len)
        } else {
            let pick = rng.below(seeds.len());
            mutate(&mut rng, &seeds[pick])
        };
        try_all!(
            &input,
            hello::Hello,
            hello::AuthOk,
            hello::AuthFail,
            hello::Ping,
            hello::Bye,
            sync::SyncOffer,
            sync::SyncRequest,
            sync::SyncDone,
            sync::EventsBatch,
            sync::Ack,
            events::Event,
            events::MessageCreated,
            events::GroupCreated,
            events::MemberChange,
            ephemeral::Ephemeral,
            peers::Peers,
            policy::Policy,
            policy::PolicyAck,
            enroll::EnrollRequest,
            enroll::EnrollChallenge,
            enroll::EnrollApproved,
            enroll::EnrollRejected,
            file::FileRequest,
            file::FileInfo,
            file::FileChunk,
            file::FileDone,
            file::FileCancel,
            file::FileError,
            diag::DiagPortCheck,
            diag::DiagPortResult,
            diag::DiagAuditPull,
            diag::DiagAuditResult,
        );
    }
}
