use std::{io, mem, net::SocketAddrV4, os::fd::AsRawFd, time::Duration};

use socket2::{Domain, Protocol, Socket, Type};

use crate::probe::linux_timestamp;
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
    // 协议 0 不接收报文；安装过滤器和时间戳后再启用 ETH_P_ALL。
    let capture = Socket::new(
        Domain::from(libc::AF_PACKET),
        Type::DGRAM,
        Some(Protocol::from(0)),
    )
    .map_err(permission_error)?;
    attach_filter(&capture, &exchange)?;
    linux_timestamp::enable(&capture)?;
    let mut address: libc::sockaddr_ll = unsafe { mem::zeroed() };
    address.sll_family = libc::AF_PACKET as u16;
    address.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
    // SAFETY: 地址结构已初始化，长度与地址类型一致。
    if unsafe {
        libc::bind(
            capture.as_raw_fd(),
            (&address as *const libc::sockaddr_ll).cast(),
            mem::size_of_val(&address) as libc::socklen_t,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let capture = nonblocking(capture)?;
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
    let (len, address, timestamp) = linux_timestamp::receive(socket, &mut header, libc::MSG_TRUNC)?;
    // SAFETY: AF_PACKET 套接字返回 sockaddr_ll。
    let address = unsafe { &*address.as_ptr().cast::<libc::sockaddr_ll>() };
    Ok(Frame {
        header,
        len: if u16::from_be(address.sll_protocol) == libc::ETH_P_IP as u16 {
            len
        } else {
            0
        },
        outgoing: address.sll_pkttype == libc::PACKET_OUTGOING,
        timestamp,
    })
}

fn attach_filter(socket: &Socket, exchange: &Exchange) -> io::Result<()> {
    fn instruction(code: u32, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter {
            code: code as u16,
            jt,
            jf,
            k,
        }
    }

    let load_byte = libc::BPF_LD | libc::BPF_B | libc::BPF_ABS;
    let load_word = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let compare = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let local = u32::from(*exchange.local.ip());
    let remote = u32::from(*exchange.remote.ip());
    let outgoing_ports =
        (u32::from(exchange.local.port()) << 16) | u32::from(exchange.remote.port());
    let incoming_ports =
        (u32::from(exchange.remote.port()) << 16) | u32::from(exchange.local.port());

    // SOCK_DGRAM 的报文从 IP 头开始；两方向分别核对地址和端口，保留完整报文长度。
    let mut filter = [
        instruction(load_byte, 0, 0, 0),
        instruction(libc::BPF_ALU | libc::BPF_AND | libc::BPF_K, 0xf0, 0, 0),
        instruction(compare, 0x40, 0, 18),
        instruction(load_byte, 9, 0, 0),
        instruction(compare, 6, 0, 16),
        instruction(libc::BPF_LD | libc::BPF_H | libc::BPF_ABS, 6, 0, 0),
        instruction(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, 0x3fff, 14, 0),
        instruction(libc::BPF_LDX | libc::BPF_B | libc::BPF_MSH, 0, 0, 0),
        instruction(load_word, 12, 0, 0),
        instruction(compare, local, 0, 4),
        instruction(load_word, 16, 0, 0),
        instruction(compare, remote, 0, 2),
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_IND, 0, 0, 0),
        instruction(compare, outgoing_ports, 6, 0),
        instruction(load_word, 12, 0, 0),
        instruction(compare, remote, 0, 5),
        instruction(load_word, 16, 0, 0),
        instruction(compare, local, 0, 3),
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_IND, 0, 0, 0),
        instruction(compare, incoming_ports, 0, 1),
        instruction(libc::BPF_RET | libc::BPF_K, u32::MAX, 0, 0),
        instruction(libc::BPF_RET | libc::BPF_K, 0, 0, 0),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: 内核同步复制 BPF 程序，指针与长度在调用期间有效。
    if unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ATTACH_FILTER,
            (&program as *const libc::sock_fprog).cast(),
            mem::size_of_val(&program) as libc::socklen_t,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
