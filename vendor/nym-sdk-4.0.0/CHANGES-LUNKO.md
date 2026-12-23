# Changes in LUNKO's copy of nym-sdk 4.0.0

The crate is nym-sdk 4.0.0 as published on crates.io by Nym Technologies SA under the Apache License 2.0
(`LICENSE-APACHE`). LUNKO Studio changed it on 16.12.2026 as listed here; each changed file says so at its
top.

| File | Change | Why |
|---|---|---|
| `src/mixnet/stream/mod.rs` | A stream has a delivery mode. `InOrder`, the default, is the strict order the crate had. `Arrival` hands every `Data` frame to the reader as it arrives, drops a frame seen before within a window of 4096 sequence numbers, and drops a frame older than that window. Frames that overtake the `Open` keep the orphan buffer and its limits. Tests for both modes are in the same file. | Strict order made one frame lost in the mixnet hold every later frame back for tens of seconds or for the rest of the session, until TLS handshakes and name lookups inside the tunnel timed out. |
| `src/ipr_wrapper/ip_mix_stream.rs` | The stream to the IP packet router opens in the mode `IPR_DELIVERY` (`Arrival`), defined next to the modes in `src/mixnet/stream/mod.rs`, where a test without a network checks it. | Each frame from the router carries whole IP packets; TCP inside the tunnel orders its own segments. |
| `src/mixnet/paths.rs`, `src/mixnet/client.rs`, `Cargo.toml` | Two test modules build only with the new feature `upstream-dev-tests`. | They need dev crates of the Nym repository (`nym-test-utils`, `nym-pemstore` as a dev crate) that the published package does not carry; without the gate the crate's own tests do not build at all. |

Every other stream, including the byte streams of `MixnetStream`, keeps the strict order.

The crate's tests run from `../Cargo.toml`: `cargo test -p nym-sdk --lib` (tokio's `test-util` comes from `../harness`).
