//! Which programs listen on a port of this PC.

use windows::Win32::Foundation::{CloseHandle, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_core::PWSTR;

const IPV4: u32 = 2;

/// The programs that listen on `port` over IPv4, by file name in lower case,
/// or nothing when Windows won't name every one of them.
#[must_use]
pub fn listeners(port: u16) -> Option<Vec<String>> {
    owners(port)?.into_iter().map(program).collect()
}

fn owners(port: u16) -> Option<Vec<u32>> {
    // A count and then six numbers for each listener, with room for 2,700.
    let mut table = vec![0_u32; 1 << 14];
    let mut bytes = u32::try_from(size_of_val(table.as_slice())).ok()?;
    // SAFETY: the table is as many bytes long as `bytes` says, and both
    // outlive the call.
    let read = unsafe {
        GetExtendedTcpTable(
            Some(table.as_mut_ptr().cast()),
            &raw mut bytes,
            false,
            IPV4,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if read != NO_ERROR.0 {
        return None;
    }
    let (count, rows) = table.split_first()?;
    let (rows, _rest) = rows.as_chunks::<6>();
    Some(
        rows.iter()
            .take(usize::try_from(*count).ok()?)
            // The port is in network order, in the lower half.
            .filter(|[_, _, at, ..]| *at & 0xFFFF == u32::from(port.to_be()))
            .map(|[.., pid]| *pid)
            .collect(),
    )
}

fn program(pid: u32) -> Option<String> {
    let mut path = vec![0_u16; 1 << 10];
    let mut long = u32::try_from(path.len()).ok()?;
    // SAFETY: `path` has room for `long` characters and outlives the call, and
    // the process is closed once, after its only use.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &raw mut long,
        );
        let _closed = CloseHandle(process);
        read.ok()?;
    }
    let path = String::from_utf16_lossy(path.get(..usize::try_from(long).ok()?)?);
    let name = std::path::Path::new(&path).file_name()?;
    Some(name.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_port_is_known_by_the_program_that_listens_on_it() {
        let any = (std::net::Ipv4Addr::LOCALHOST, 0);
        let held = std::net::TcpListener::bind(any).unwrap();
        let port = held.local_addr().unwrap().port();
        let ours = std::env::current_exe().unwrap();
        let ours = ours.file_name().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(super::listeners(port), Some(vec![ours]));
        drop(held);
        assert_eq!(super::listeners(port), Some(Vec::new()));
    }
}
