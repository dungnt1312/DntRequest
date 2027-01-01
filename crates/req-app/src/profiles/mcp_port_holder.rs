//! Who has the port the app's own MCP server was to use: another profile of the app by its name, else the program.

use super::profile_windows;
use req_core::profile_store::ProfileStore;

/// The sentence for the settings. `None`: nobody listens there, so the reason is another one.
pub fn why_taken(store: &ProfileStore, port: u16) -> Option<String> {
    let pid = listener(port)?;
    let holder = if pid == std::process::id() {
        "this window".to_string()
    } else if let Some(profile) = profile_windows::profile_of_process(store, pid) {
        format!("the profile \"{profile}\"")
    } else {
        profile_windows::exe_of(pid).and_then(|exe| Some(std::path::Path::new(&exe).file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| "another program".into())
    };
    Some(format!("Port {port} is used by {holder}, so the server is off. Choose another port."))
}

/// The process that listens on this port of 127.0.0.1 or of every address.
#[cfg(windows)]
fn listener(port: u16) -> Option<u32> {
    use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER};
    use windows::Win32::Networking::WinSock::AF_INET;
    // The table grows between two questions now and then.
    let mut bytes = 0u32;
    for _ in 0..5 {
        // Of u32, as its rows are.
        let mut table = vec![0u32; (bytes as usize).div_ceil(4)];
        let place = (!table.is_empty()).then(|| table.as_mut_ptr().cast());
        // SAFETY: the table is `bytes` long and lives through the call.
        let status = unsafe { GetExtendedTcpTable(place, &mut bytes, false, u32::from(AF_INET.0), TCP_TABLE_OWNER_PID_LISTENER, 0) };
        if status != 0 || table.is_empty() {
            continue;
        }
        const ROW: usize = size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        // State, local address, local port (network order), remote address, remote port, process.
        let rows = table[1..].chunks_exact(ROW).take(table[0] as usize);
        return rows.filter(|row| u16::from_be(row[2] as u16) == port).find(|row| matches!(u32::from_be(row[1]), 0 | 0x7f00_0001)).map(|row| row[5]);
    }
    None
}

#[cfg(not(windows))]
fn listener(_: u16) -> Option<u32> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::{listener, why_taken};
    use req_core::data_root::AppDirs;
    use req_core::profile_store::ProfileStore;
    use std::net::TcpListener;

    #[test]
    fn a_taken_port_names_who_has_it() {
        let store = ProfileStore::new(AppDirs::at(&std::env::temp_dir().join("req-no-profiles-here")));
        let taken = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        assert_eq!(listener(port), Some(std::process::id()));
        assert_eq!(why_taken(&store, port).unwrap(), format!("Port {port} is used by this window, so the server is off. Choose another port."));
        // 135 is the RPC endpoint mapper of Windows; its process tells nobody its name.
        assert!(why_taken(&store, 135).is_none_or(|text| text.contains("used by")));
        drop(taken);
        assert_eq!(why_taken(&store, port), None);
    }
}
