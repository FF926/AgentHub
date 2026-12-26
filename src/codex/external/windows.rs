//! Direct Windows AF_UNIX transport to the existing Codex control socket.
//! The proxy relays these same bytes. Connecting here avoids repeatedly
//! spawning a CLI when a closed desktop has left a stale socket behind.
use std::{
    io::{self, Read, Write},
    mem::size_of,
    os::windows::io::{AsRawSocket, FromRawSocket, OwnedSocket},
    path::Path,
    sync::Arc,
};
use windows_sys::Win32::Networking::WinSock::*;

struct Winsock;
impl Drop for Winsock {
    fn drop(&mut self) {
        // SAFETY: one cleanup per successful WSAStartup, after socket close.
        unsafe { WSACleanup() };
    }
}

struct Connection {
    socket: OwnedSocket,
    _init: Winsock,
}

#[derive(Clone)]
pub(super) struct Stream(Arc<Connection>);

impl Stream {
    pub(super) fn connect(path: &Path) -> Option<Self> {
        let path = path.to_str()?.as_bytes();
        let mut addr = SOCKADDR_UN {
            sun_family: AF_UNIX,
            ..Default::default()
        };
        if path.len() >= addr.sun_path.len() || path.contains(&0) {
            return None;
        }
        for (dst, &byte) in addr.sun_path.iter_mut().zip(path) {
            *dst = byte as i8;
        }
        // SAFETY: all buffers live through the respective call. The address
        // is zero-terminated, never truncated, and was checked by socket().
        // OwnedSocket takes sole ownership before any further fallible step.
        unsafe {
            if WSAStartup(0x0202, &mut WSADATA::default()) != 0 {
                return None;
            }
            let init = Winsock;
            let raw = WSASocketW(
                AF_UNIX.into(),
                SOCK_STREAM,
                0,
                std::ptr::null(),
                0,
                WSA_FLAG_NO_HANDLE_INHERIT | WSA_FLAG_OVERLAPPED,
            );
            if raw == INVALID_SOCKET {
                return None;
            }
            let socket = OwnedSocket::from_raw_socket(raw as _);
            let timeout = 4000u32;
            if setsockopt(
                raw,
                SOL_SOCKET,
                SO_SNDTIMEO,
                (&raw const timeout).cast(),
                size_of::<u32>() as i32,
            ) != 0
                || connect(
                    raw,
                    (&raw const addr).cast(),
                    size_of::<SOCKADDR_UN>() as i32,
                ) != 0
            {
                return None;
            }
            Some(Self(Arc::new(Connection {
                socket,
                _init: init,
            })))
        }
    }

    fn raw(&self) -> SOCKET {
        self.0.socket.as_raw_socket() as SOCKET
    }

    pub(super) fn shutdown(&self) {
        // SAFETY: the guard owns a reference while waking blocked readers.
        unsafe { shutdown(self.raw(), SD_BOTH) };
    }
}

fn transferred(n: i32) -> io::Result<usize> {
    if n == SOCKET_ERROR {
        // SAFETY: read the current thread's immediately preceding socket error.
        Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }))
    } else {
        Ok(n as usize)
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = buf.len().min(i32::MAX as usize) as i32;
        // SAFETY: recv is synchronous, with exclusive access to len bytes.
        transferred(unsafe { recv(self.raw(), buf.as_mut_ptr(), len, 0) })
    }
}
impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = buf.len().min(i32::MAX as usize) as i32;
        // SAFETY: send reads at most len bytes before returning.
        transferred(unsafe { send(self.raw(), buf.as_ptr(), len, 0) })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
