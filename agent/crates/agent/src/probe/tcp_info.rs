use std::{io, mem, time::Duration};

use tokio::net::TcpStream;

use super::AgentError;

#[cfg(target_os = "linux")]
pub(super) fn rtt(stream: &TcpStream) -> Result<Duration, AgentError> {
    use std::os::fd::AsRawFd;

    let mut info: libc::tcp_info = unsafe { mem::zeroed() };
    let mut len = mem::size_of_val(&info) as libc::socklen_t;
    // SAFETY: 套接字有效，输出缓冲区及长度指针可写。
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            libc::TCP_INFO,
            (&mut info as *mut libc::tcp_info).cast(),
            &mut len,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    if (len as usize) < mem::offset_of!(libc::tcp_info, tcpi_total_retrans) + mem::size_of::<u32>()
    {
        return Err("内核未返回完整 TCP RTT 数据".into());
    }
    handshake_rtt(info.tcpi_rtt, info.tcpi_total_retrans)
}

#[cfg(windows)]
pub(super) fn rtt(stream: &TcpStream) -> Result<Duration, AgentError> {
    use std::{os::windows::io::AsRawSocket, ptr};
    use windows_sys::Win32::Networking::WinSock::{
        TCP_INFO_v0, WSAGetLastError, WSAIoctl, SIO_TCP_INFO,
    };

    let version = 0_u32;
    let mut info: TCP_INFO_v0 = unsafe { mem::zeroed() };
    let mut len = 0_u32;
    // SAFETY: 输入和输出缓冲区的大小与系统接口所需结构一致，同步调用。
    if unsafe {
        WSAIoctl(
            stream.as_raw_socket() as usize,
            SIO_TCP_INFO,
            (&version as *const u32).cast(),
            mem::size_of_val(&version) as u32,
            (&mut info as *mut TCP_INFO_v0).cast(),
            mem::size_of_val(&info) as u32,
            &mut len,
            ptr::null_mut(),
            None,
        )
    } != 0
    {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }).into());
    }
    if len < mem::size_of_val(&info) as u32 {
        return Err("系统未返回完整 TCP RTT 数据".into());
    }
    handshake_rtt(info.RttUs, u32::from(info.SynRetrans))
}

fn handshake_rtt(microseconds: u32, retransmissions: u32) -> Result<Duration, AgentError> {
    if retransmissions != 0 {
        return Err("TCPing 首次 SYN 未及时收到回应（发生重传）".into());
    }
    Ok(Duration::from_micros(u64::from(microseconds)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_measured_rtt_without_retransmission_wait() {
        assert_eq!(
            handshake_rtt(39_710, 0).unwrap(),
            Duration::from_micros(39_710)
        );
        assert_eq!(handshake_rtt(0, 0).unwrap(), Duration::ZERO);
        assert!(handshake_rtt(39_710, 1).is_err());
    }
}
