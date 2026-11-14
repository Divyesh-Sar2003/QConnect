# Test results — the 18 specification scenarios

Run on 2026-11-14, build 0.1.0, on **one** Windows 11 PC (192.168.70.52). No second
computer, Mac, Ubuntu machine, second VLAN or router was available, so the scenarios
that need them have **not been run**. They are listed with the procedure to run them;
nothing below is claimed beyond what was actually observed.

"Automated" means a test in this repository that starts real application cores, which
talk to each other over real UDP/TCP sockets with TLS on the loopback interface. No
peer is simulated. Run them all with `cargo test --workspace`.

| # | Scenario | Result | Evidence |
|---|---|---|---|
| 1 | Two Windows computers in the same VLAN | **Partly** — one PC, two processes | Phase 3 run: two CLI instances found each other through the real LAN broadcast on 192.168.70.255. Two separate computers: not run. |
| 2 | Windows and macOS in the same VLAN | **Not run** | No Mac. The macOS build itself has never been compiled. |
| 3 | Windows and Ubuntu in the same VLAN | **Not run** | No Ubuntu machine. The Ubuntu build has never been compiled. |
| 4 | Computers on different VLANs | **Not run** | Needs two VLANs. The parts are tested separately: directed-broadcast targets (`targets_cover_all_layers_and_dedupe`), manual peers and peer exchange (`two_engines_discover_each_other_over_unicast`, `build_filters_stale_and_sorts_newest_first`). |
| 5 | Broadcast discovery disabled | **Passed on one PC** | Every core test runs with broadcast off and connects through manual peers; Phase 3 CLI run on ports 47020/47021. |
| 6 | Manual peer connection | **Passed on one PC** | `create_org_enroll_connect_revoke`, `two_managers_connect_exchange_frames_and_dedupe`; Test Connection between two cores (Phase 4). |
| 7 | Discovery relay enabled | **Partly** — logic only | `relays_only_to_other_subnets`, `reply_and_relay_packets_do_not_trigger_replies`. A real dual-homed computer relaying between two networks: not run. |
| 8 | Network cable disconnected | **Not run** | Needs a second computer to observe from. Interface change detection is tested (`diff_detects_add_remove_change`). |
| 9 | Wi-Fi disconnected | **Not run** | As 8. |
| 10 | Computer restarted | **Not run** | Depends on start at sign-in, which was built in Phase 11 and has not been exercised (the test PC was deliberately not changed). |
| 11 | Application restarted | **Passed on one PC** | `messages_sync_offline_queue_and_restore` stops and restarts a device and it catches up; `restore_from_old_state_fast_forwards_own_sequence`; desktop app and CLI peers restarted repeatedly during Phases 7–10. |
| 12 | Employee temporarily offline | **Passed on one PC** | `offline_messages_recovered_on_connect_in_both_directions`, `messages_sync_offline_queue_and_restore`: messages wait in the sender's queue and arrive when the device returns; groups deliver through other members (`group_shares_history_when_allowed_and_relays_through_members`). |
| 13 | Multiple simultaneous conversations | **Passed on one PC** — small scale | `random_interleaving_with_disconnects_converges`, `random_group_changes_converge`, `groups_relay_roles_mentions_and_removal` (three devices, direct and group conversations at once). No load test with many users. |
| 14 | Multiple simultaneous file transfers | **Passed on one PC** | `four_simultaneous_transfers`; 1 GiB over loopback in 1.2 s (`throughput_on_loopback`, run by hand). |
| 15 | Duplicate message prevention | **Passed on one PC** | `lost_ack_causes_resend_but_never_a_duplicate`, `tampering_foreign_authors_and_seq_conflicts_are_refused`. |
| 16 | Peer authentication failure | **Passed on one PC** | `untrusted_dialer_is_rejected_and_denied`, `replayed_hello_from_another_session_is_rejected`, `tampered_or_wrong_org_or_wrong_version_is_dropped`, `unenrolled_sides_yield_restricted_and_foreign_org_rejected`. |
| 17 | Unauthorized device attempting to connect | **Passed on one PC** | `unknown_client_rejected_unless_enrollment_open`, `untrusted_devices_and_impostors_get_nothing` (files), `create_org_enroll_connect_revoke` (a revoked device is disconnected and refused), `policy_propagation_audit_pull_and_deactivation`. |
| 18 | Application running without internet access | **Partly** — see finding | The application process holds only its three LAN ports and opens no Internet connection. Running with the Internet actually disconnected: not run. |

**Summary: 8 passed on one PC, 4 partly, 6 not run.** The product is not ready to be
called 1.0 until the "not run" and "partly" rows have been run on real hardware; no
`v1.0.0` tag has been created.

## Finding in scenario 18: the Windows WebView runtime contacts the Internet

Observed with the release build, 25 s after start (`Get-NetTCPConnection` by process):

* `qtonz-connect.exe`: listening on its messaging and file TCP ports and its discovery
  UDP port. **No outbound connection.**
* `msedgewebview2.exe` (Microsoft's WebView2 runtime, which draws the window):
  connections to `8.8.4.4:443`, `8.8.8.8:443` and Microsoft addresses
  (`40.104.x.x:443`).

That traffic is the runtime's own (secure DNS and Microsoft services), not messages,
names or files: the page it displays is bundled in the application and loads nothing
from outside. Passing `--disable-background-networking --disable-component-update`
to the runtime did not stop it. On a network with no Internet route these connections
simply fail; that has not been observed directly. An office that wants none of it
should block the PCs' Internet access at the firewall or apply Microsoft's WebView2
group policies. It does not exist on macOS and Ubuntu, which use the system WebKit.

## Other checks run in this phase

| Check | Result |
|---|---|
| `cargo test --workspace` | 220 tests pass (including 8 parser and batch-counting tests, and the tests for the handshake cap and the event rate limit added in this phase) |
| Parser robustness (`crates/qtonz-proto/tests/robustness.rs`) | 30 000 000 rounds per test with `QTONZ_FUZZ_ITERS=30000000`, 88 s: no panic, no hang, no oversized buffer. This is seeded random and mutated input on stable Rust, **not** the coverage-guided `cargo fuzz` run of one hour per parser that the plan called for (it needs a nightly toolchain and is poorly supported on Windows). |
| `cargo audit` 0.23 (668 crates, 1509 advisories) | **No known vulnerabilities.** 8 warnings, all in indirect dependencies of the window toolkit: unmaintained `mach`, `proc-macro-error`, `zbus_names`, `zvariant`, `zvariant_derive`; `glib` 0.18.5 unsound iterator (RUSTSEC-2024-0429, Linux only, a function this project does not call); `async-executor` 1.14.0 yanked. |
| `npm audit` | 0 vulnerabilities |
| Security checklist | `docs/ops/security-checklist.md` |
| Windows installers | Built; **not installed** (see `docs/07-development-roadmap.md`, Phase 11) |
| Soak with 50 devices on 3 machines | **Not run** (one machine) |

## How to run the scenarios that are still open

Install the same build on each computer (`docs/ops/deployment.md`), create the
organization on one and enroll the others. Write the outcome in the table above.

* **1, 2, 3** — two computers on one network, defaults. Expected: each appears in the
  other's Directory within a few seconds; a message and a file go both ways. On macOS,
  allow Local Network when asked.
* **4** — computers on two VLANs listed in Network Settings ▸ Broadcast targets.
  Expected with router forwarding of directed broadcasts: as scenario 1. Without it:
  Diagnostics shows 0 replies for the remote target; adding one manual peer connects
  them, and the others on that network follow within a minute.
* **7** — a computer with a network card in each of two networks, relay enabled.
  Expected: devices on one network appear on the other without manual peers.
* **8, 9** — pull the cable / switch Wi-Fi off for 20 s, then for 2 minutes. Expected:
  the peer shows offline after about 45 s; messages written meanwhile show as waiting
  and are delivered after reconnection, once.
* **10** — restart a computer with messages waiting for it. Expected: after sign-in the
  application is in the tray without being opened, and the messages arrive.
* **18** — disconnect the office from the Internet. Expected: no change in behaviour.
