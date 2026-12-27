use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use windows::Win32::NetworkManagement::IpHelper::GetBestInterfaceEx;
use windows::Win32::Networking::WinSock::{SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};

use super::DefaultRouteDetails;
pub(super) use super::netdev_impl::{get_state, home_router};

/// The interface that Windows would use for an address on the internet. Reads
/// the routing table only, nothing is sent.
fn best_interface(ip: IpAddr) -> Option<u32> {
    let mut index = 0;
    let r = match SocketAddr::new(ip, 0) {
        SocketAddr::V4(a) => {
            let a = SOCKADDR_IN::from(a);
            unsafe { GetBestInterfaceEx(std::ptr::from_ref(&a).cast::<SOCKADDR>(), &mut index) }
        }
        SocketAddr::V6(a) => {
            let a = SOCKADDR_IN6::from(a);
            unsafe { GetBestInterfaceEx(std::ptr::from_ref(&a).cast::<SOCKADDR>(), &mut index) }
        }
    };
    // 1 is the loopback interface.
    (r == 0 && index > 1).then_some(index)
}

#[allow(clippy::unused_async)]
pub async fn default_route() -> Option<DefaultRouteDetails> {
    let v4 = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
    let v6 = IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111));
    let index = best_interface(v4).or_else(|| best_interface(v6))?;
    Some(DefaultRouteDetails { interface_name: format!("interface {index}") })
}
