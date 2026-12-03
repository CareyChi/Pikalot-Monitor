use std::{io, mem, os::fd::AsRawFd, time::Duration};

use socket2::{SockAddr, SockAddrStorage, Socket};

pub(super) fn enable(socket: &Socket) -> io::Result<()> {
    let enabled: libc::c_int = 1;
    // SAFETY: 套接字有效，选项指针指向对应长度的整数。
    if unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TIMESTAMPNS,
            (&enabled as *const libc::c_int).cast(),
            mem::size_of_val(&enabled) as libc::socklen_t,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn receive(
    socket: &Socket,
    buffer: &mut [u8],
    flags: libc::c_int,
) -> io::Result<(usize, SockAddr, Duration)> {
    let mut address: SockAddrStorage = unsafe { mem::zeroed() };
    let mut control: [libc::cmsghdr; 3] = unsafe { mem::zeroed() };
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut message: libc::msghdr = unsafe { mem::zeroed() };
    message.msg_name = (&mut address as *mut SockAddrStorage).cast();
    message.msg_namelen = mem::size_of_val(&address) as libc::socklen_t;
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = mem::size_of_val(&control) as _;
    // SAFETY: 所有输出指针均指向有效的可写缓冲区，控制缓冲区按 cmsghdr 对齐。
    let len = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, flags) };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    if message.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::other("内核时间戳控制消息被截断"));
    }
    // SAFETY: recvmsg 返回的地址位于 sockaddr_storage 中，长度由内核填写。
    let address = unsafe { SockAddr::new(address, message.msg_namelen) };
    let timestamp = timestamp(&message)?;
    Ok((len as usize, address, timestamp))
}

fn timestamp(message: &libc::msghdr) -> io::Result<Duration> {
    // SAFETY: message 的控制缓冲区来自已完成的 recvmsg；遍历受 msg_controllen 限制。
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET
                && (*header).cmsg_type == libc::SO_TIMESTAMPNS
                && (*header).cmsg_len as usize
                    >= libc::CMSG_LEN(mem::size_of::<libc::timespec>() as u32) as usize
            {
                let time = libc::CMSG_DATA(header)
                    .cast::<libc::timespec>()
                    .read_unaligned();
                if time.tv_sec >= 0 && (0..1_000_000_000).contains(&time.tv_nsec) {
                    return Ok(Duration::new(time.tv_sec as u64, time.tv_nsec as u32));
                }
            }
            header = libc::CMSG_NXTHDR(message, header);
        }
    }
    Err(io::Error::other("内核未返回有效报文时间戳"))
}

pub(super) fn rtt(sent: Duration, received: Duration) -> io::Result<Duration> {
    received
        .checked_sub(sent)
        .ok_or_else(|| io::Error::other("内核报文时间戳逆序"))
}
