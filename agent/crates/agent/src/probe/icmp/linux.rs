use std::{io, mem::MaybeUninit, net::SocketAddr, slice, time::Duration};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use tokio::{
    io::{unix::AsyncFd, Interest},
    time::{timeout_at, Instant},
};
use uuid::Uuid;

use super::{
    packet::{matching_reply, request, PACKET_LEN},
    permission_error, AgentError, Replies, COUNT,
};

pub(super) async fn run(
    address: SocketAddr,
    deadline: Instant,
    token: Uuid,
) -> Result<Duration, AgentError> {
    let ipv4 = address.is_ipv4();
    let protocol = if ipv4 {
        Protocol::ICMPV4
    } else {
        Protocol::ICMPV6
    };
    let socket = Socket::new(Domain::for_address(address), Type::RAW, Some(protocol))
        .map_err(|error| permission_error(error, "需要 CAP_NET_RAW"))?;
    socket.set_nonblocking(true)?;
    // SAFETY: Socket 独占文件描述符，交由 AsyncFd 持有至释放。
    let socket = unsafe { AsyncFd::register(socket) }.map_err(io::Error::from)?;
    let mut replies = Replies::default();
    if let Ok(Err(error)) = timeout_at(
        deadline,
        exchange(&socket, address, deadline, token, &mut replies),
    )
    .await
    {
        replies.failure(error);
    }
    replies.finish()
}

async fn exchange(
    socket: &AsyncFd<Socket>,
    address: SocketAddr,
    deadline: Instant,
    token: Uuid,
    replies: &mut Replies,
) -> Result<(), AgentError> {
    let destination = SockAddr::from(address);
    let mut sent = [None; COUNT];
    for (sequence, send_time) in sent.iter_mut().enumerate() {
        if Instant::now() >= deadline {
            break;
        }
        let packet = request(address.is_ipv4(), token, sequence);
        match socket
            .async_io(Interest::WRITABLE, |socket| {
                let started = Instant::now();
                socket.send_to(&packet, &destination)?;
                Ok(started)
            })
            .await
        {
            Ok(started) => *send_time = Some(started),
            Err(error) => replies.failure(permission_error(error, "需要 CAP_NET_RAW")),
        }
    }

    let mut remaining = sent.iter().flatten().count();
    // 接收完整回显和最长 IPv4 头，多留一字节以识别超长报文。
    let mut buffer = [MaybeUninit::uninit(); 60 + PACKET_LEN + 1];
    while remaining > 0 && Instant::now() < deadline {
        let (len, source) = socket
            .async_io(Interest::READABLE, |socket| socket.recv_from(&mut buffer))
            .await?;
        let received = Instant::now();
        // SAFETY: recv_from 已初始化前 len 个字节。
        let packet = unsafe { slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), len) };
        if let Some(sequence) = source
            .as_socket()
            .and_then(|source| matching_reply(address, source, token, packet))
        {
            if let Some(started) = sent[sequence].take() {
                replies.record(sequence, received - started, received, deadline);
                remaining -= 1;
            }
        }
    }
    Ok(())
}
