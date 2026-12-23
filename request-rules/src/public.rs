//! Which addresses are on the public internet, and which of those are next to this
//! computer all the same.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Ranges that are not for the public internet, with how many bits name the range.
/// From the IANA registries of special purpose addresses, multicast and IPv4 space.
const NOT_PUBLIC_V4: [(Ipv4Addr, u32); 15] = [
    // Unspecified, "this network"
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    // Private
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    // Between a provider and its customers (carrier-grade NAT)
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    // Loopback
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    // Link-local, where cloud servers find their own secrets
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    // Private
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    // Kept for protocols
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    // Documentation
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    // Old gateways to IPv6 (6to4)
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    // Private
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    // Benchmarking
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    // Documentation
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    // Multicast
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    // Never given out, and broadcast
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

/// The part of IPv6 that is given out to the public internet, and what is taken out
/// of it again. Everything else is not public: loopback, unique-local, link-local,
/// multicast and all that nobody has been given yet.
const GIVEN_OUT_V6: (Ipv6Addr, u32) = (Ipv6Addr::new(0x2000, 0, 0, 0, 0, 0, 0, 0), 3);
const NOT_PUBLIC_V6: [(Ipv6Addr, u32); 4] = [
    // Kept for protocols, benchmarking and names of machines
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 23),
    // Documentation
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20),
    // An early test network, given back
    (Ipv6Addr::new(0x3ffe, 0, 0, 0, 0, 0, 0, 0), 16),
];

/// Whether an address may be contacted. One of IPv6 that stands for one of IPv4 is
/// as public as that one.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

/// Whether `address` is in the same network as `own`, one of this computer's. With IPv6
/// everything at home has a public address, so [`is_public`] does not tell the visitor's
/// printer from a server. A network there has 64 bits. With IPv4 it is rare that this
/// computer has a public address itself; how large its network is then is not known here,
/// and 24 bits are the usual.
pub fn is_beside(address: IpAddr, own: IpAddr) -> bool {
    match (address.to_canonical(), own.to_canonical()) {
        (IpAddr::V4(address), IpAddr::V4(own)) => is_in(address, (own, 24)),
        (IpAddr::V6(address), IpAddr::V6(own)) => is_in(address, (own, 64)),
        _ => false,
    }
}

/// Whether an address starts with the bits that name a range of the same kind.
fn is_in<A: Into<IpAddr>>(address: A, (range, bits): (A, u32)) -> bool {
    let from_the_left = |address: A| match address.into() {
        IpAddr::V4(address) => u128::from(address.to_bits()) << 96,
        IpAddr::V6(address) => address.to_bits(),
    };
    (from_the_left(address) ^ from_the_left(range)).leading_zeros() >= bits
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    !NOT_PUBLIC_V4.into_iter().any(|range| is_in(address, range))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let within = |range| is_in(address, range);
    let v4 = |high: u16, low: u16| Ipv4Addr::from_bits(u32::from(high) << 16 | u32::from(low));
    match address.segments() {
        // Compatible, which takes in `::` and `::1`; mapped; and the public form of
        // NAT64
        [0, 0, 0, 0, 0, 0 | 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            is_public_v4(v4(high, low))
        }
        // 6to4
        [0x2002, high, low, ..] => is_public_v4(v4(high, low)),
        // Teredo: its server, and the client with every bit turned over
        [0x2001, 0, high, low, _, _, client_high, client_low] => {
            is_public_v4(v4(high, low)) && is_public_v4(v4(!client_high, !client_low))
        }
        _ => within(GIVEN_OUT_V6) && !NOT_PUBLIC_V6.into_iter().any(within),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(address: &str) -> bool {
        is_public(address.parse().unwrap())
    }

    /// The first and last address of each range that is refused, with its
    /// neighbours outside where those are public.
    #[test]
    fn addresses_of_ipv4_outside_the_public_internet() {
        for (before, first, last, after) in [
            ("", "0.0.0.0", "0.255.255.255", "1.0.0.0"),
            ("9.255.255.255", "10.0.0.0", "10.255.255.255", "11.0.0.0"),
            (
                "100.63.255.255",
                "100.64.0.0",
                "100.127.255.255",
                "100.128.0.0",
            ),
            (
                "126.255.255.255",
                "127.0.0.0",
                "127.255.255.255",
                "128.0.0.0",
            ),
            (
                "169.253.255.255",
                "169.254.0.0",
                "169.254.255.255",
                "169.255.0.0",
            ),
            (
                "172.15.255.255",
                "172.16.0.0",
                "172.31.255.255",
                "172.32.0.0",
            ),
            ("191.255.255.255", "192.0.0.0", "192.0.0.255", "192.0.1.0"),
            ("192.0.1.255", "192.0.2.0", "192.0.2.255", "192.0.3.0"),
            (
                "192.88.98.255",
                "192.88.99.0",
                "192.88.99.255",
                "192.88.100.0",
            ),
            (
                "192.167.255.255",
                "192.168.0.0",
                "192.168.255.255",
                "192.169.0.0",
            ),
            (
                "198.17.255.255",
                "198.18.0.0",
                "198.19.255.255",
                "198.20.0.0",
            ),
            (
                "198.51.99.255",
                "198.51.100.0",
                "198.51.100.255",
                "198.51.101.0",
            ),
            (
                "203.0.112.255",
                "203.0.113.0",
                "203.0.113.255",
                "203.0.114.0",
            ),
            ("223.255.255.255", "224.0.0.0", "239.255.255.255", ""),
            ("", "240.0.0.0", "255.255.255.255", ""),
        ] {
            for refused in [first, last] {
                assert!(!public(refused), "{refused}");
            }
            for neighbour in [before, after] {
                assert!(neighbour.is_empty() || public(neighbour), "{neighbour}");
            }
        }
        for refused in [
            "127.0.0.1",
            "169.254.169.254",
            "192.168.1.1",
            "100.100.100.200",
        ] {
            assert!(!public(refused), "{refused}");
        }
        for address in ["1.1.1.1", "93.184.215.14", "208.80.154.224"] {
            assert!(public(address), "{address}");
        }
    }

    #[test]
    fn addresses_of_ipv6_outside_the_public_internet() {
        for refused in [
            "::",
            "::1",
            // Unique-local, link-local and what link-local replaced
            "fc00::1",
            "fd12:3456:789a::1",
            "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "fe80::1",
            "febf::1",
            "fec0::1",
            // Multicast
            "ff02::1",
            "ff0e::1",
            // Documentation
            "2001:db8::1",
            "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
            "3fff::1",
            "3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff",
            // Benchmarking, names of machines, and the rest of that range
            "2001:2::1",
            "2001:10::1",
            "2001:20::1",
            "2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
            "3ffe::1",
            // NAT64 for use inside a network, IPv4 in translation, discarding, and
            // routers that name a program
            "64:ff9b:1::808:808",
            "::ffff:0:808:808",
            "100::1",
            "5f00::1",
            // Nobody's
            "4000::1",
            "1fff::1",
        ] {
            assert!(!public(refused), "{refused}");
        }
        for address in [
            "2000::1",
            "2001:200::1",
            "2001:db7:ffff:ffff:ffff:ffff:ffff:ffff",
            "2001:db9::1",
            "2001:4860:4860::8888",
            "2606:4700::1111",
            "2a02:ec80:300:ed1a::1",
            "3ffd::1",
            "3fff:1000::1",
        ] {
            assert!(public(address), "{address}");
        }
    }

    #[test]
    fn neighbours_of_this_computer() {
        for (address, own, beside) in [
            // Itself, the first and the last of its network, and those around it
            ("2a02:810:1:2::5", "2a02:810:1:2::5", true),
            ("2a02:810:1:2::", "2a02:810:1:2::5", true),
            ("2a02:810:1:2:ffff:ffff:ffff:ffff", "2a02:810:1:2::5", true),
            ("2a02:810:1:1:ffff:ffff:ffff:ffff", "2a02:810:1:2::5", false),
            ("2a02:810:1:3::", "2a02:810:1:2::5", false),
            ("93.184.215.0", "93.184.215.14", true),
            ("93.184.215.255", "93.184.215.14", true),
            ("93.184.214.255", "93.184.215.14", false),
            ("93.184.216.0", "93.184.215.14", false),
            // The same address in another form
            ("::ffff:93.184.215.1", "93.184.215.14", true),
            ("93.184.215.1", "2a02:810:1:2::5", false),
        ] {
            let [address, own] = [address, own].map(|address| address.parse().unwrap());
            assert_eq!(is_beside(address, own), beside, "{address} and {own}");
        }
    }

    #[test]
    fn an_ipv4_address_inside_an_ipv6_one_counts_as_itself() {
        let forms = |v4: Ipv4Addr| {
            let [a, b, c, d] = v4.octets().map(u16::from);
            let (high, low) = (a << 8 | b, c << 8 | d);
            // Teredo turns the client's bits over; 8.8.8.8 is the server.
            let teredo = [0x2001, 0, 0x808, 0x808, 0, 0, !high, !low];
            let by_teredo = [0x2001, 0, high, low, 0, 0, !0x808, !0x808];
            [
                ("compatible", [0, 0, 0, 0, 0, 0, high, low]),
                ("mapped", [0, 0, 0, 0, 0, 0xffff, high, low]),
                ("NAT64", [0x64, 0xff9b, 0, 0, 0, 0, high, low]),
                ("6to4", [0x2002, high, low, 0, 0, 0, 0, 1]),
                ("Teredo client", teredo),
                ("Teredo server", by_teredo),
            ]
        };
        for v4 in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "198.18.0.1",
            "203.0.113.7",
            "255.255.255.255",
        ] {
            for (form, v6) in forms(v4.parse().unwrap()) {
                assert!(!is_public(Ipv6Addr::from(v6).into()), "{form} of {v4}");
            }
        }
        for v4 in ["8.8.8.8", "93.184.215.14"] {
            for (form, v6) in forms(v4.parse().unwrap()) {
                assert!(is_public(Ipv6Addr::from(v6).into()), "{form} of {v4}");
            }
        }
    }
}
