//! The copy of `nym-http-api-client` names no public resolver: the Nym client's own names are looked up by
//! the operating system, and the static tables of the Nym network's hosts still answer.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};

use nym_http_api_client::HickoryDnsResolver;

#[test]
fn no_public_resolver_is_named() {
    let resolver = HickoryDnsResolver::new();
    assert!(
        resolver.default_name_servers().is_empty(),
        "{:?}",
        resolver.default_name_servers()
    );
    assert!(
        resolver.get_name_servers().is_empty(),
        "{:?}",
        resolver.get_name_servers()
    );
    let fresh: HickoryDnsResolver = HickoryDnsResolver::thread_resolver();
    assert!(fresh.get_name_servers().is_empty());
}

#[tokio::test]
async fn names_go_to_the_operating_system() {
    let resolver: HickoryDnsResolver = HickoryDnsResolver::thread_resolver();
    let found: Vec<IpAddr> = resolver
        .resolve_str("localhost")
        .await
        .expect("the system resolves localhost")
        .collect();
    assert!(found.iter().all(IpAddr::is_loopback), "{found:?}");
    assert!(!found.is_empty());
}

#[tokio::test]
async fn the_static_table_still_answers_first() {
    let resolver: HickoryDnsResolver = HickoryDnsResolver::thread_resolver();
    let pinned = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
    resolver.set_static_preresolve(HashMap::from([(
        "directory.nym.invalid".to_string(),
        vec![pinned],
    )]));
    let found: Vec<IpAddr> = resolver
        .resolve_str("directory.nym.invalid")
        .await
        .expect("the static table answers")
        .collect();
    assert_eq!(found, [pinned]);
}

#[tokio::test]
async fn a_name_nobody_knows_fails() {
    let resolver: HickoryDnsResolver = HickoryDnsResolver::thread_resolver();
    assert!(resolver.resolve_str("nothing-here.invalid").await.is_err());
}
