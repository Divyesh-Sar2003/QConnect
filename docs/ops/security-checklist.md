# Security checklist — review against `docs/05-security-model.md`

Reviewed 2026-11-14 against the code of build 0.1.0. "Test" names a test in this
repository; "Code" names where the control lives when no test covers it directly.
Items marked **Open** are documented in the security model but are not in the code.

## Identity and trust

| Control (doc 05) | Status | Evidence |
|---|---|---|
| A discovery packet is never proof of identity; it only causes a TLS connection (§8) | In place | `tampered_or_wrong_org_or_wrong_version_is_dropped`, `untrusted_dialer_is_rejected_and_denied` |
| Ed25519 device and organization keys; no home-made cryptography (§2) | In place | `ed25519-dalek`, `rustls`, `chacha20poly1305`, `argon2` only |
| TLS 1.3 only, both sides authenticated, keys pinned (§5) | In place | Code: `transport/tls.rs` (`with_protocol_versions(&[TLS13])`); `trusted_pair_handshakes_and_exporters_match` |
| HELLO signed and bound to the TLS session (§5.5) | In place | `replayed_hello_from_another_session_is_rejected` |
| Joining needs an administrator's approval with a compared code; no shared password, no anonymous access (§4) | In place | `create_org_enroll_connect_revoke`, `unknown_client_rejected_unless_enrollment_open` |
| A device that is not enrolled can only send enrollment frames (§4.1) | In place | `unenrolled_sides_yield_restricted_and_foreign_org_rejected`; at most 5 such sessions (`MAX_RESTRICTED`) |
| Revoked or deactivated devices are disconnected and refused by every device that has the new list (§7) | In place | `create_org_enroll_connect_revoke`, `policy_propagation_audit_pull_and_deactivation` |
| A device that is offline is never shown as having a policy it has not acknowledged (§7) | In place | Same test: the propagation view shows the offline device behind until it returns |
| Private key encrypted at rest, wrapping key in the OS keychain (§3.1) | In place on Windows | macOS Keychain and Linux Secret Service: **not verified** |

## Messages and files

| Control | Status | Evidence |
|---|---|---|
| Every event is signed; tampered, foreign or conflicting events are refused (§6) | In place | `tampering_foreign_authors_and_seq_conflicts_are_refused` |
| Only current members' content counts in a group (§6) | In place | `forged_or_missing_creation`, `late_removal_rebuilds_the_view_the_same_on_every_device` |
| Messages to offline devices are kept and retried, never dropped (doc 02 §6) | In place | `offline_messages_recovered_on_connect_in_both_directions`, `lost_ack_causes_resend_but_never_a_duplicate` |
| Files only to trusted devices that may read the message; hash verified (§9) | In place | `untrusted_devices_and_impostors_get_nothing`, `a_corrupted_copy_is_detected_and_another_holder_serves_the_file` |
| Safe file names; type taken from the content; programs never downloaded or opened automatically (§9) | In place | `names_are_made_safe`, `type_comes_from_the_content`, `executables_are_recognized_by_their_last_extension` |
| Image previews decoded under a size limit (§9) | In place | Code: `qtonz-core/src/files.rs` (`THUMB_MAX_PIXELS`, `image::Limits`) |
| Disk-fill limit per file (§8) | **Removed** | At the owner's request there is no file size limit. A member can fill another member's disk only with files that member chooses to download; automatic download applies to images up to the policy limit. |

## Hostile input and abuse

| Control | Status | Evidence |
|---|---|---|
| Frame length checked before allocating; 1 MiB control frames (§8) | In place | `codec_rejects_oversized_before_allocating`, `frame_decoder_refuses_a_huge_length_without_allocating` |
| CBOR nesting limited to 32 (§8) | In place | Code: `qtonz-proto/src/cbor.rs`; `payload_decoding_survives_hostile_cbor` |
| Parsers survive arbitrary bytes | In place | `crates/qtonz-proto/tests/robustness.rs`, 30 million rounds each. Not coverage-guided fuzzing. |
| Discovery packets rate-limited per source (§8) | In place | `rate_limiter_caps_per_window` |
| Per-address handshake limit; refused for 60 s after three failures (§8) | In place | `untrusted_dialer_is_rejected_and_denied` |
| At most 64 handshakes in progress (§8) | In place (added 2026-11-14) | `handshakes_in_progress_are_capped_and_slots_are_freed` |
| Per-peer event rate limit, 200/s soft and 1 000/s hard (§8) | In place (added 2026-11-14), with a burst allowance | `event_flood_is_slowed_then_disconnected`, `a_burst_is_free_then_the_soft_limit_pauses_in_proportion`, `a_sustained_flood_is_disconnected`. The first 20 000 events on a connection are not limited, so that a device catching up on history is not slowed; see doc 05 §10a. |
| Ordering never depends on clocks (§8) | In place | `random_interleaving_with_disconnects_converges` |

## Application shell

| Control | Status | Evidence |
|---|---|---|
| Content Security Policy: scripts and pages only from the application itself (§9) | In place | `src-tauri/tauri.conf.json` |
| The window can call only the listed commands; no general file or shell access (§9) | In place | `src-tauri/capabilities/default.json`: window controls and the file chooser only |
| Message text shown as text, never as HTML (§9) | In place | React rendering; no `dangerouslySetInnerHTML` in `src/` |
| Updates installed only with a valid signature | Built, **untested** | `docs/ops/deployment.md` §9 |
| Firewall rules limited to the program and to Domain/Private networks | Built, **not observed installed** | `src-tauri/windows/hooks.nsh` |
| No Internet access by the application | In place for the application process | `tests/scenarios/RESULTS.md`, scenario 18: the WebView2 runtime does contact Microsoft and DNS servers |

## Audit

| Control | Status | Evidence |
|---|---|---|
| Security and administrator actions recorded on the device that saw them (§10) | In place | `create_org_enroll_connect_revoke` (audit trail) |
| An administrator can read a device's log; the read is itself logged; others are refused (§10) | In place | `policy_propagation_audit_pull_and_deactivation` |

## Known limitations (unchanged, doc 05 §11)

Encryption is between devices (TLS), not end-to-end; revocation reaches devices as
they connect; the organization key is the root of trust and is not rotated; the
message database is not encrypted on disk (use BitLocker/FileVault/LUKS); names and
ports are visible in discovery packets on the LAN. These are stated in the
administrator guide.

## Open items before a production release

1. ~~Cap on handshakes in progress, and the per-peer event rate limit~~ — added 2026-11-14. The rate limit has been exercised with synthetic frame costs over a real connection, not with a real flood of signed events.
2. Code signing of the Windows installers and notarization on macOS.
3. Keychain behaviour on macOS and Ubuntu.
4. Coverage-guided fuzzing on Linux (`cargo fuzz`) in addition to the seeded tests.
5. Everything marked "not run" in `tests/scenarios/RESULTS.md`.
