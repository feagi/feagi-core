//! Why a server can't start, in words for people

use core::net::SocketAddr;
use std::io::ErrorKind;

pub(crate) const SERVER_SET_UP_FAILED: &str = "The brain server can't start. Try again. If that doesn't help, restart the computer.";

/// `address` couldn't be listened on. `port_for` says who connects there
pub(crate) fn cant_listen(address: SocketAddr, port_for: &str, cause: Option<ErrorKind>) -> String {
    match cause {
        Some(ErrorKind::AddrInUse) => format!("The brain server can't start, because another program already uses {address}, its address for {port_for}. Often that is another FEAGI, perhaps in the background. Close it, or choose another port."),
        Some(ErrorKind::PermissionDenied) => format!("The brain server can't start, because this computer doesn't allow it to use {address}, its address for {port_for}. Choose another port above 1023."),
        Some(ErrorKind::AddrNotAvailable) => format!("The brain server can't start, because {ip}, its address for {port_for}, isn't an address of this computer. Use 127.0.0.1 for this computer only, or 0.0.0.0 to let other devices on a network you trust connect too.", ip = address.ip()),
        _ => format!("The brain server can't start, because {address}, its address for {port_for}, can't be opened. Try another port. If that doesn't help, use 127.0.0.1, which works for this computer only."),
    }
}

pub(crate) fn same_address(address: &SocketAddr) -> String {
    format!("The brain server can't start, because bodies and apps have the same address, {address}. Give one of them another port.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cause_has_its_own_words() {
        let address: SocketAddr = "192.0.2.1:80".parse().unwrap();
        let said = |kind| cant_listen(address, "small boards", Some(kind));
        assert_eq!(said(ErrorKind::AddrInUse), "The brain server can't start, because another program already uses 192.0.2.1:80, its address for small boards. Often that is another FEAGI, perhaps in the background. Close it, or choose another port.");
        assert_eq!(said(ErrorKind::PermissionDenied), "The brain server can't start, because this computer doesn't allow it to use 192.0.2.1:80, its address for small boards. Choose another port above 1023.");
        assert_eq!(said(ErrorKind::AddrNotAvailable), "The brain server can't start, because 192.0.2.1, its address for small boards, isn't an address of this computer. Use 127.0.0.1 for this computer only, or 0.0.0.0 to let other devices on a network you trust connect too.");
        let other = "The brain server can't start, because 192.0.2.1:80, its address for small boards, can't be opened. Try another port. If that doesn't help, use 127.0.0.1, which works for this computer only.";
        assert_eq!(said(ErrorKind::Other), other);
        assert_eq!(cant_listen(address, "small boards", None), other);
        assert_eq!(same_address(&address), "The brain server can't start, because bodies and apps have the same address, 192.0.2.1:80. Give one of them another port.");
        assert_eq!(SERVER_SET_UP_FAILED, "The brain server can't start. Try again. If that doesn't help, restart the computer.");
    }
}
