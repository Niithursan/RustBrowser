//! A way for a locked-down network process to our own test server, which is on this
//! computer: no container reaches that over the network, and none should. Test builds only.
//!
//! The test makes named pipes that every container may open, and carries what goes
//! through them to the server. The lockdown stays as it is. There are two pipes for each
//! connection, one for each direction, because a read that waits
//! would keep the same pipe from being written.

use super::{failed, wide};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    os::windows::io::{AsRawHandle, FromRawHandle},
    ptr,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND},
    System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES,
    },
};

/// Everybody, every container and every LPAC one, also at low integrity.
const FOR_ALL: &str = "D:(A;;GA;;;WD)(A;;GA;;;S-1-15-2-1)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)";
/// How long the other end is given to make the pipes for one more connection.
const WAIT: Duration = Duration::from_secs(10);

/// Where every connection comes in, and what it sends goes.
fn there(tunnel: &str) -> String {
    format!(r"\\.\pipe\{tunnel}")
}

/// Where what the server says to one connection comes back: named after what that sent
/// first, which no other sends.
fn back(tunnel: &str, own: [u8; 8]) -> String {
    format!(r"\\.\pipe\{tunnel}-{:x}", u64::from_le_bytes(own))
}

/// The test's end: makes a tunnel to the server at this address, which lasts until the
/// test ends, and gives its name. Any number of processes may use it, one after the other
/// or at once.
pub fn dig(server: SocketAddr) -> io::Result<String> {
    let digits = super::container::random_digits().map_err(io::Error::other)?;
    let tunnel = format!("rust-browser-test-{digits}");
    let mut next = pipe(&there(&tunnel), PIPE_ACCESS_INBOUND)?;
    let name = tunnel.clone();
    thread::spawn(move || {
        while visited(&next).is_ok() {
            // Made at once, so that there is always one to open.
            let Ok(after) = pipe(&there(&tunnel), PIPE_ACCESS_INBOUND) else {
                return;
            };
            let from = std::mem::replace(&mut next, after);
            let tunnel = tunnel.clone();
            // A visitor who leaves early is no error.
            thread::spawn(move || drop(join(from, &tunnel, server)));
        }
    });
    Ok(name)
}

/// Joins one connection to the server.
fn join(mut from: File, tunnel: &str, server: SocketAddr) -> io::Result<()> {
    let mut own = [0; 8];
    from.read_exact(&mut own)?;
    let to = pipe(&back(tunnel, own), PIPE_ACCESS_OUTBOUND)?;
    visited(&to)?;
    carry(from, to, TcpStream::connect(server)?)
}

/// The locked-down process's end: gives an address in it whose connections all lead
/// through the tunnel.
pub fn enter(tunnel: &str) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let tunnel = tunnel.to_owned();
    thread::spawn(move || {
        for (number, connection) in (0_u32..).zip(listener.incoming().flatten()) {
            let mut own = [0; 8];
            own[..4].copy_from_slice(&std::process::id().to_le_bytes());
            own[4..].copy_from_slice(&number.to_le_bytes());
            let tunnel = tunnel.clone();
            // One without the test's end closes its connection.
            thread::spawn(move || -> io::Result<()> {
                let mut to = open(&there(&tunnel), File::options().write(true))?;
                to.write_all(&own)?;
                let from = open(&back(&tunnel, own), File::options().read(true))?;
                carry(from, to, connection)
            });
        }
    });
    Ok(address)
}

/// Opens a pipe, once the other end has made it or has one that is free.
fn open(name: &str, options: &OpenOptions) -> io::Result<File> {
    let since = Instant::now();
    loop {
        match options.open(name) {
            Err(error)
                if [ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY]
                    .map(|code| Some(code as i32))
                    .contains(&error.raw_os_error())
                    && since.elapsed() < WAIT =>
            {
                thread::sleep(Duration::from_millis(1));
            }
            done => return done,
        }
    }
}

/// Carries what comes out of `from` to the connection, and what comes from that into `to`,
/// on threads of their own, until either ends.
fn carry(mut from: File, mut to: File, connection: TcpStream) -> io::Result<()> {
    connection.set_nodelay(true)?;
    // Shared, not cloned: cloning a socket fails in a locked-down process that was started
    // from PowerShell as an administrator, as on GitHub's runners (WSAEINVAL).
    let connection = Arc::new(connection);
    let other = Arc::clone(&connection);
    thread::spawn(move || {
        let _ = io::copy(&mut from, &mut &*connection);
        let _ = connection.shutdown(Shutdown::Write);
    });
    thread::spawn(move || {
        let _ = io::copy(&mut &*other, &mut to);
    });
    Ok(())
}

fn pipe(name: &str, way: u32) -> io::Result<File> {
    let (text, name) = (wide(FOR_ALL), wide(name));
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `text` is NUL-terminated; Windows writes a new descriptor to `descriptor`.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::other(failed("describe who may open a pipe")));
    }
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: the name is NUL-terminated and `security` outlives the call. The error is
    // read before anything can change it; the descriptor is freed once, after its use.
    let (handle, error) = unsafe {
        let handle = CreateNamedPipeW(
            name.as_ptr(),
            way,
            PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            &security,
        );
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        (handle, error)
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(error);
    }
    // SAFETY: the handle was just made and nothing else owns it.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// Waits until the other end has opened this pipe.
fn visited(pipe: &File) -> io::Result<()> {
    // SAFETY: the handle is open, and waiting for it needs no memory of ours.
    let ok = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) } != 0;
    let error = io::Error::last_os_error();
    // Also by one who has left again, which reading it then shows.
    let already = [ERROR_PIPE_CONNECTED, ERROR_NO_DATA]
        .map(|code| Some(code as i32))
        .contains(&error.raw_os_error());
    if ok || already { Ok(()) } else { Err(error) }
}
