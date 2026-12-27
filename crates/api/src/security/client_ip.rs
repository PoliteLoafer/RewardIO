use axum::http::HeaderMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Finds the address a request came from, for rate limiting.
///
/// Without proxies it is the TCP peer. Behind `trusted_proxy_hops` reverse proxies, each of
/// which appends the address it received the request from to `X-Forwarded-For`, it is the entry
/// the outermost proxy wrote. Entries to the left of it were sent by the client and may be
/// forged, so they are never used.
///
/// An IPv4 address is returned as such even if a dual-stack socket or proxy wrote it as IPv6
/// (`::ffff:203.0.113.7`).
#[derive(Clone, Copy, Debug)]
pub struct ClientIp {
    trusted_proxy_hops: usize,
}

impl ClientIp {
    #[must_use]
    pub fn new(trusted_proxy_hops: usize) -> Self {
        Self { trusted_proxy_hops }
    }

    /// `peer` is `None` when the server runs without connection info (tests); all such requests
    /// then share the unspecified address.
    #[must_use]
    pub fn resolve(self, peer: Option<IpAddr>, headers: &HeaderMap) -> IpAddr {
        let peer = peer
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            .to_canonical();
        if self.trusted_proxy_hops == 0 {
            return peer;
        }

        let forwarded: Vec<&str> = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .collect();

        // Fewer entries than proxies: the request did not come through them; use the peer.
        let Some(entry) = forwarded
            .len()
            .checked_sub(self.trusted_proxy_hops)
            .and_then(|index| forwarded.get(index))
        else {
            return peer;
        };
        parse_entry(entry).unwrap_or_else(|| {
            // Every client then counts as the proxy, so this must not go unnoticed.
            tracing::warn!(
                entry,
                "the proxy sent an X-Forwarded-For entry that is no address"
            );
            peer
        })
    }
}

/// Reads an entry of `X-Forwarded-For`: an address, which some proxies follow with a port
/// (`203.0.113.7:51234`, `[2001:db8::1]:443`).
fn parse_entry(entry: &str) -> Option<IpAddr> {
    let bare = entry
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(entry);
    bare.parse::<IpAddr>()
        .or_else(|_not_bare| entry.parse::<SocketAddr>().map(|address| address.ip()))
        .ok()
        .map(|address| address.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const PEER: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));

    fn forwarded_for(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append("x-forwarded-for", HeaderValue::from_static(value));
        }
        headers
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn without_proxies_the_header_is_ignored() {
        let headers = forwarded_for(&["203.0.113.7"]);

        assert_eq!(ClientIp::new(0).resolve(Some(PEER), &headers), PEER);
    }

    #[test]
    fn behind_one_proxy_the_last_entry_is_the_client() {
        let headers = forwarded_for(&["198.51.100.66, 203.0.113.7"]);

        // The first entry came from the client itself and is ignored.
        assert_eq!(
            ClientIp::new(1).resolve(Some(PEER), &headers),
            ip("203.0.113.7")
        );
    }

    #[test]
    fn behind_two_proxies_the_entry_before_the_inner_proxy_is_the_client() {
        let headers = forwarded_for(&["198.51.100.66", "203.0.113.7, 192.0.2.10"]);

        assert_eq!(
            ClientIp::new(2).resolve(Some(PEER), &headers),
            ip("203.0.113.7")
        );
    }

    #[test]
    fn an_entry_may_carry_a_port_or_be_ipv4_in_ipv6() {
        for (entry, expected) in [
            ("203.0.113.7:51234", "203.0.113.7"),
            ("::ffff:203.0.113.7", "203.0.113.7"),
            ("[::ffff:203.0.113.7]:443", "203.0.113.7"),
            ("2001:db8::1", "2001:db8::1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("[2001:db8::1]:443", "2001:db8::1"),
        ] {
            assert_eq!(
                ClientIp::new(1).resolve(Some(PEER), &forwarded_for(&[entry])),
                ip(expected),
                "{entry}"
            );
        }
        let mapped_peer = Some(ip("::ffff:203.0.113.7"));
        assert_eq!(
            ClientIp::new(0).resolve(mapped_peer, &HeaderMap::new()),
            ip("203.0.113.7")
        );
    }

    #[test]
    fn missing_or_bad_entries_fall_back_to_the_peer() {
        let client_ip = ClientIp::new(1);

        assert_eq!(client_ip.resolve(Some(PEER), &HeaderMap::new()), PEER);
        assert_eq!(
            client_ip.resolve(Some(PEER), &forwarded_for(&["not-an-ip"])),
            PEER
        );
    }
}
