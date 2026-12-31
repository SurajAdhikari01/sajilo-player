//! The address other devices in the house open.
//!
//! There was a `sajilo.local` name too, announced over mDNS. It resolved on
//! this computer but not dependably on phones, so only the IP address is shown.

use std::net::{IpAddr, Ipv4Addr};

/// The address to open on a device, with the port unless it's 80.
#[must_use]
pub fn ip_url(ip: IpAddr, port: u16) -> String {
    let host = match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    if port == 80 {
        format!("http://{host}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// This computer's address on the home network, out of `interfaces`.
///
/// Each is a name and an address. `route` is the address used to reach the internet: right on most
/// computers, but a VPN's own address while one is on, which phones can't open.
#[must_use]
pub fn home_address(
    route: Option<Ipv4Addr>,
    interfaces: &[(String, Ipv4Addr)],
) -> Option<Ipv4Addr> {
    let mut at_home = interfaces
        .iter()
        .filter(|(name, ip)| ip.is_private() && !is_virtual(name))
        .map(|(_, ip)| *ip);
    if route.is_some_and(|r| at_home.clone().any(|ip| ip == r)) {
        return route;
    }
    at_home.next().or(route)
}

/// Tunnels, and networks that exist only inside this computer.
pub(crate) fn is_virtual(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    crate::vpn::is_vpn_interface(name)
        || [
            "bridge",
            "docker",
            "br-",
            "veth",
            "virbr",
            "vmnet",
            "vboxnet",
            "vethernet",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIFI: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);
    const TUNNEL: Ipv4Addr = Ipv4Addr::new(10, 2, 0, 2);

    fn on(list: &[(&str, Ipv4Addr)]) -> Vec<(String, Ipv4Addr)> {
        list.iter().map(|(n, ip)| ((*n).to_owned(), *ip)).collect()
    }

    #[test]
    fn urls_leave_out_port_80() {
        assert_eq!(ip_url(WIFI.into(), 80), "http://192.168.1.20");
        assert_eq!(ip_url(WIFI.into(), 8483), "http://192.168.1.20:8483");
    }

    #[test]
    fn a_vpn_never_hides_the_home_address() {
        let interfaces = on(&[("utun4", TUNNEL), ("en0", WIFI)]);
        assert_eq!(home_address(Some(TUNNEL), &interfaces), Some(WIFI));
    }

    #[test]
    fn the_connected_network_wins_over_others() {
        let cable = Ipv4Addr::new(192, 168, 1, 30);
        let docker = Ipv4Addr::new(172, 17, 0, 1);
        let interfaces = on(&[("docker0", docker), ("en0", WIFI), ("en7", cable)]);
        assert_eq!(home_address(Some(cable), &interfaces), Some(cable));
        assert_eq!(home_address(None, &interfaces), Some(WIFI));
    }

    #[test]
    fn falls_back_to_the_route_and_then_to_nothing() {
        let public = Ipv4Addr::new(203, 0, 113, 9);
        assert_eq!(home_address(Some(public), &[]), Some(public));
        assert_eq!(home_address(None, &[]), None);
    }
}
