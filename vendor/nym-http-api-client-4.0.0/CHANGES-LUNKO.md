# Changes in LUNKO's copy of nym-http-api-client 4.0.0

The crate is nym-http-api-client 4.0.0 as published on crates.io by Nym Technologies SA under the Apache
License 2.0 (`LICENSE-APACHE`). LUNKO Studio changed it in December 2026 as listed here; each changed file
says so at its top.

| File | Change | Why |
|---|---|---|
| `src/dns/mod.rs` | Names are looked up by the operating system (`getaddrinfo`) instead of the DNS-over-TLS and DNS-over-HTTPS resolvers of Quad9 and Cloudflare; the default nameserver group is empty. The static tables of the Nym network's own hosts still answer first and as a fallback. | LUNKO adds no third-party service: the Nym client's direct connections are only the Nym network's own directory and entry gateway. |
| `src/registry.rs` | The certificates of the Nym network's own hosts are checked against Mozilla's list inside the program (`src/tls.rs`, already used for the gateways) instead of by the operating system. | The check of Windows may ask the issuer over the network whether a certificate was taken back, and let a service of Windows fetch a list of its own: direct requests to somebody else that nobody approved. |

The checks are in `../harness/tests/resolver.rs`.
