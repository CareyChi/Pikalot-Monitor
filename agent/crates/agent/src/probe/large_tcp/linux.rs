use std::{io, mem, net::SocketAddrV4, os::fd::AsRawFd, time::Duration};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::{unix::AsyncFd, Interest},
    time::{timeout_at, Instant},
};
use uuid::Uuid;

use super::{permission_error, AgentError, AsyncReceive, Exchange, Frame, TIMEOUT, TIMEOUT_ERROR};

pub(in crate::probe) async fn run(
    remote: SocketAddrV4,
    size: u16,
    used: &mut bool,
) -> Result<Duration, AgentError> {
    let sender =
        Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::TCP)).map_err(permission_error)?;
    sender.set_header_included_v4(true)?;
    sender.connect(&remote.into())?;
    let source = sender
        .local_addr()?
        .as_socket_ipv4()
        .expect("IPv4 原始套接字的本地地址");

    // 由内核分配并独占源端口，探测结束或取消时随套接字释放。
    let reservation = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    reservation.bind(&SocketAddrV4::new(*source.ip(), 0).into())?;
    let local = reservation
        .local_addr()?
        .as_socket_ipv4()
        .expect("IPv4 端口预留的本地地址");

    let exchange = Exchange {
        local,
        remote,
        sequence: Uuid::new_v4().as_fields().0,
        size,
    };
    // ETH_P_ALL 订阅可收到 PACKET_OUTGOING，SOCK_DGRAM 从网络层开始交付。
    let capture = nonblocking(
        Socket::new(
            Domain::from(libc::AF_PACKET),
            Type::DGRAM,
            Some(Protocol::from(i32::from((libc::ETH_P_ALL as u16).to_be()))),
        )
        .map_err(permission_error)?,
    )?;
    let sender = nonblocking(sender)?;
    let packet = exchange.syn();
    let sent = timeout_at(
        Instant::now() + TIMEOUT,
        sender.async_io(Interest::WRITABLE, |socket| {
            let sent = Instant::now();
            socket.send(&packet)?;
            Ok(sent)
        }),
    )
    .await
    .map_err(|_| TIMEOUT_ERROR)?
    .map_err(permission_error)?;
    *used = true;
    exchange.response(sent, Capture(capture)).await
}

fn nonblocking(socket: Socket) -> io::Result<AsyncFd<Socket>> {
    socket.set_nonblocking(true)?;
    // SAFETY: Socket 独占文件描述符，交由 AsyncFd 持有至释放。
    unsafe { AsyncFd::register(socket) }.map_err(io::Error::from)
}

struct Capture(AsyncFd<Socket>);

impl AsyncReceive for Capture {
    async fn frame(&mut self) -> io::Result<Frame> {
        self.0.async_io(Interest::READABLE, capture_frame).await
    }
}

fn capture_frame(socket: &Socket) -> io::Result<Frame> {
    let mut header = [0; 120];
    // SAFETY: sockaddr_ll 的整数和数组字段都允许零初始化。
    let mut address: libc::sockaddr_ll = unsafe { mem::zeroed() };
    let mut address_len = mem::size_of_val(&address) as libc::socklen_t;
    // SAFETY: 两个输出缓冲区可写，传入长度与其容量一致。
    let len = unsafe {
        libc::recvfrom(
            socket.as_raw_fd(),
            header.as_mut_ptr().cast(),
            header.len(),
            libc::MSG_TRUNC,
            (&mut address as *mut libc::sockaddr_ll).cast(),
            &mut address_len,
        )
    };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Frame {
        header,
        len: if u16::from_be(address.sll_protocol) == libc::ETH_P_IP as u16 {
            len as usize
        } else {
            0
        },
        outgoing: address.sll_pkttype == libc::PACKET_OUTGOING,
    })
}
