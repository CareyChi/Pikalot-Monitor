use std::{
    cell::UnsafeCell,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    slice,
    sync::Arc,
    time::Duration,
};

use tokio::{task::spawn_blocking, time::Instant};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    NetworkManagement::IpHelper::{
        GetIpErrorString, Icmp6CreateFile, Icmp6ParseReplies, Icmp6SendEcho2, IcmpCloseHandle,
        IcmpCreateFile, IcmpParseReplies, IcmpSendEcho2, ICMPV6_ECHO_REPLY_LH, ICMP_ECHO_REPLY,
        IP_GENERAL_FAILURE, IP_REQ_TIMED_OUT, IP_STATUS_BASE, IP_SUCCESS,
    },
    Networking::WinSock::{AF_INET6, IN6_ADDR, IN6_ADDR_0, SOCKADDR_IN6, SOCKADDR_IN6_0},
    System::{
        Threading::{
            CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
        },
        IO::{CancelIoEx, IO_STATUS_BLOCK},
    },
};

use super::{payload, permission_error, same_source, AgentError, Replies, COUNT, PAYLOAD_LEN};

// 为回显头、数据、ICMP 错误和异步 IO_STATUS_BLOCK 留出对齐空间。
const REPLY_HEADER: usize = if size_of::<ICMP_ECHO_REPLY>() > size_of::<ICMPV6_ECHO_REPLY_LH>() {
    size_of::<ICMP_ECHO_REPLY>()
} else {
    size_of::<ICMPV6_ECHO_REPLY_LH>()
};
const REPLY_WORDS: usize =
    (REPLY_HEADER + PAYLOAD_LEN + 8 + size_of::<IO_STATUS_BLOCK>()).div_ceil(size_of::<u64>());
const REPLY_SIZE: u32 = (REPLY_WORDS * size_of::<u64>()) as u32;

pub(super) async fn run(
    address: SocketAddr,
    deadline: Instant,
    token: Uuid,
) -> Result<Duration, AgentError> {
    let canceled = CancelEvent(Arc::new(event()?));
    let signal = Arc::clone(&canceled.0);
    let outcome = spawn_blocking(move || exchange(address, deadline, token, &signal)).await?;
    drop(canceled);
    outcome
}

struct CancelEvent(Arc<OwnedHandle>);

impl Drop for CancelEvent {
    fn drop(&mut self) {
        // SAFETY: 当前引用保证事件句柄仍有效。
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: 创建无名手动复位事件，返回的有效句柄由 OwnedHandle 管理。
    let handle = unsafe { CreateEventW(null(), 1, 0, null()) };
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

struct IcmpHandle(HANDLE);

impl IcmpHandle {
    fn open(address: SocketAddr) -> Result<Self, AgentError> {
        // SAFETY: 两个构造函数均无参数。
        let handle = unsafe {
            if address.is_ipv4() {
                IcmpCreateFile()
            } else {
                Icmp6CreateFile()
            }
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(windows_error(io::Error::last_os_error()))
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for IcmpHandle {
    fn drop(&mut self) {
        // SAFETY: 句柄由 IcmpCreateFile 或 Icmp6CreateFile 返回，且仅关闭一次。
        unsafe { IcmpCloseHandle(self.0) };
    }
}

struct Request {
    completion: OwnedHandle,
    data: [u8; PAYLOAD_LEN],
    reply: UnsafeCell<[u64; REPLY_WORDS]>,
}

impl Request {
    fn send(&self, handle: HANDLE, address: SocketAddr, wait_ms: u32) -> Submission {
        let event = self.completion.as_raw_handle();
        let reply = self.reply.get().cast();
        let data = self.data.as_ptr().cast();
        // SAFETY: 事件、请求数据和对齐的回包缓冲区均存活到操作完成。
        // 异步接口在返回前消耗地址参数，Windows 在系统层匹配 ICMP 标识和序号。
        let count = unsafe {
            match address {
                SocketAddr::V4(address) => IcmpSendEcho2(
                    handle,
                    event,
                    None,
                    null(),
                    u32::from_ne_bytes(address.ip().octets()),
                    data,
                    PAYLOAD_LEN as u16,
                    null(),
                    reply,
                    REPLY_SIZE,
                    wait_ms,
                ),
                SocketAddr::V6(address) => Icmp6SendEcho2(
                    handle,
                    event,
                    None,
                    null(),
                    &SOCKADDR_IN6::default(),
                    &ipv6_address(address),
                    data,
                    PAYLOAD_LEN as u16,
                    null(),
                    reply,
                    REPLY_SIZE,
                    wait_ms,
                ),
            }
        };
        if address.is_ipv6() && count == ERROR_IO_PENDING {
            return Submission::Pending;
        }
        if count == 0 {
            let error = io::Error::last_os_error();

            if error.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
                Submission::Pending
            } else if error.raw_os_error() == Some(IP_REQ_TIMED_OUT as i32) {
                Submission::Ready(Ok(None))
            } else {
                Submission::Ready(Err(windows_error(error)))
            }
        } else {
            Submission::Ready(self.read(address, count))
        }
    }

    fn completed(&self, address: SocketAddr) -> Result<Option<Duration>, AgentError> {
        let reply = self.reply.get().cast();

        // SAFETY: 等待方已确认完成事件发出，系统不再占用回包缓冲区。
        let count = unsafe {
            if address.is_ipv4() {
                IcmpParseReplies(reply, REPLY_SIZE)
            } else {
                Icmp6ParseReplies(reply, REPLY_SIZE)
            }
        };
        if count == 0 {
            // SAFETY: 读取当前线程上解析函数的错误码。
            status(unsafe { GetLastError() })?;
            return Ok(None);
        }
        self.read(address, count)
    }

    fn read(&self, address: SocketAddr, count: u32) -> Result<Option<Duration>, AgentError> {
        let base = self.reply.get().cast::<u8>();
        // SAFETY: 调用者只在系统完成操作后读取已初始化的缓冲区。
        let bytes = unsafe { slice::from_raw_parts(base, REPLY_SIZE as usize) };
        if address.is_ipv4() {
            let mut failure = None;
            let (headers, _) = bytes.as_chunks::<{ size_of::<ICMP_ECHO_REPLY>() }>();
            for header in headers.iter().take(count as usize) {
                // SAFETY: 每块均足以读取回显结构。Data 仅用于计算缓冲区内偏移。
                let reply = unsafe { header.as_ptr().cast::<ICMP_ECHO_REPLY>().read_unaligned() };
                if reply.Status != IP_SUCCESS {
                    if let Err(error) = status(reply.Status) {
                        failure.get_or_insert(error);
                    }
                    continue;
                }
                let source = Ipv4Addr::from(reply.Address.to_ne_bytes());
                let offset = (reply.Data as usize).wrapping_sub(base as usize);
                if source == address.ip()
                    && usize::from(reply.DataSize) == self.data.len()
                    && bytes
                        .get(offset..)
                        .is_some_and(|rest| rest.starts_with(&self.data))
                {
                    return Ok(Some(Duration::from_millis(u64::from(reply.RoundTripTime))));
                }
            }
            return failure.map_or(Ok(None), Err);
        }

        // SAFETY: 缓冲区足以容纳 IPv6 回显结构，系统已写入回包。
        let reply = unsafe { base.cast::<ICMPV6_ECHO_REPLY_LH>().read() };
        status(reply.Status)?;
        let words = reply.Address.sin6_addr;
        let mut octets = [0; 16];
        for (word, pair) in words.into_iter().zip(octets.as_chunks_mut::<2>().0) {
            *pair = word.to_ne_bytes();
        }
        let source = SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::from(octets),
            0,
            0,
            reply.Address.sin6_scope_id,
        ));
        let data_start = size_of::<ICMPV6_ECHO_REPLY_LH>();
        Ok((reply.Status == IP_SUCCESS
            && same_source(address, source)
            && bytes[data_start..].starts_with(&self.data))
        .then(|| Duration::from_millis(u64::from(reply.RoundTripTime))))
    }
}

enum Submission {
    Pending,
    Ready(Result<Option<Duration>, AgentError>),
}

struct Exchange {
    handle: IcmpHandle,
    requests: Vec<Request>,
    pending: Vec<usize>,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        if !self.pending.is_empty() {
            // SAFETY: 只取消本任务的句柄。取消发起后仍需等待完成，之后才能释放缓冲区。
            unsafe { CancelIoEx(self.handle.0, null()) };
            for &sequence in &self.pending {
                let event = self.requests[sequence].completion.as_raw_handle();
                // SAFETY: 事件为本任务独占，在确认完成前保持有效。
                unsafe { WaitForSingleObject(event, INFINITE) };
            }
        }
    }
}

fn exchange(
    address: SocketAddr,
    deadline: Instant,
    token: Uuid,
    cancel: &OwnedHandle,
) -> Result<Duration, AgentError> {
    let mut replies = Replies::default();
    let mut exchange = Exchange {
        handle: IcmpHandle::open(address)?,
        requests: (0..COUNT)
            .map(|sequence| {
                Ok(Request {
                    completion: event()?,
                    data: payload(token, sequence),
                    reply: UnsafeCell::new([0; REPLY_WORDS]),
                })
            })
            .collect::<io::Result<_>>()?,
        pending: Vec::with_capacity(COUNT),
    };
    let cancel = cancel.as_raw_handle();
    for (sequence, request) in exchange.requests.iter().enumerate() {
        let wait_ms = milliseconds_left(deadline);
        // SAFETY: 取消事件由调用方持有，等待时间为零。
        if wait_ms == 0 || unsafe { WaitForSingleObject(cancel, 0) } == WAIT_OBJECT_0 {
            break;
        }
        match request.send(exchange.handle.0, address, wait_ms) {
            Submission::Pending => exchange.pending.push(sequence),
            Submission::Ready(reply) => {
                record(&mut replies, sequence, reply, Instant::now(), deadline)
            }
        }
    }

    while !exchange.pending.is_empty() {
        let wait_ms = milliseconds_left(deadline);
        if wait_ms == 0 {
            break;
        }
        let mut events = [cancel; COUNT + 1];
        for (&sequence, event) in exchange.pending.iter().zip(&mut events[1..]) {
            *event = exchange.requests[sequence].completion.as_raw_handle();
        }
        // SAFETY: 所有事件在等待期间存活。索引 0 为取消事件，优先于回包事件。
        let ready = unsafe {
            WaitForMultipleObjects(
                (exchange.pending.len() + 1) as u32,
                events.as_ptr(),
                0,
                wait_ms,
            )
        };
        let received = Instant::now();
        match ready {
            WAIT_OBJECT_0 | WAIT_TIMEOUT => break,
            WAIT_FAILED => {
                replies.failure(windows_error(io::Error::last_os_error()));
                break;
            }
            index => {
                let sequence = exchange.pending.swap_remove(index as usize - 1);
                let reply = exchange.requests[sequence].completed(address);
                record(&mut replies, sequence, reply, received, deadline);
            }
        }
    }
    replies.finish()
}

fn record(
    replies: &mut Replies,
    sequence: usize,
    reply: Result<Option<Duration>, AgentError>,
    received: Instant,
    deadline: Instant,
) {
    match reply {
        Ok(Some(delay)) => replies.record(sequence, delay, received, deadline),
        Ok(None) => {}
        Err(error) => replies.failure(error),
    }
}

fn milliseconds_left(deadline: Instant) -> u32 {
    deadline
        .saturating_duration_since(Instant::now())
        .as_nanos()
        .div_ceil(1_000_000) as u32
}

fn ipv6_address(address: SocketAddrV6) -> SOCKADDR_IN6 {
    SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_addr: IN6_ADDR {
            u: IN6_ADDR_0 {
                Byte: address.ip().octets(),
            },
        },
        Anonymous: SOCKADDR_IN6_0 {
            sin6_scope_id: address.scope_id(),
        },
        ..Default::default()
    }
}

fn status(code: u32) -> Result<(), AgentError> {
    match code {
        IP_SUCCESS | IP_REQ_TIMED_OUT => Ok(()),
        _ => Err(windows_error(io::Error::from_raw_os_error(code as i32))),
    }
}

fn windows_error(error: io::Error) -> AgentError {
    if let Some(code) = error.raw_os_error().map(|code| code as u32) {
        if (IP_STATUS_BASE..=IP_GENERAL_FAILURE).contains(&code) {
            let mut message = [0u16; 256];
            let mut len = message.len() as u32;
            // SAFETY: message 可写，len 为以 UTF-16 码元计的容量。
            if unsafe { GetIpErrorString(code, message.as_mut_ptr(), &mut len) } == 0 {
                let end = message
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(message.len());
                return format!(
                    "ICMP IP Helper 状态 {code}：{}",
                    String::from_utf16_lossy(&message[..end]).trim()
                )
                .into();
            }
            return format!("ICMP IP Helper 状态 {code}").into();
        }
    }
    permission_error(error, "Windows IP Helper")
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use windows_sys::Win32::NetworkManagement::IpHelper::IPV6_ADDRESS_EX;

    use super::*;

    #[test]
    fn reads_ipv6_source_payload_and_rtt_from_reply_buffer() {
        let request = Request {
            completion: event().unwrap(),
            data: payload(Uuid::from_bytes([5; 16]), 1),
            reply: UnsafeCell::new([0; REPLY_WORDS]),
        };
        let target: SocketAddr = "[2001:db8::1]:0".parse().unwrap();
        let base = request.reply.get().cast::<u8>();
        let source = "2001:db8::1".parse::<Ipv6Addr>().unwrap().octets();
        let address_start =
            offset_of!(ICMPV6_ECHO_REPLY_LH, Address) + offset_of!(IPV6_ADDRESS_EX, sin6_addr);
        let rtt_start = offset_of!(ICMPV6_ECHO_REPLY_LH, RoundTripTime);
        let data_start = size_of::<ICMPV6_ECHO_REPLY_LH>();
        // SAFETY: 样本缓冲区已对齐且能容纳回显头和载荷，无系统操作借用。
        unsafe {
            base.add(address_start)
                .copy_from_nonoverlapping(source.as_ptr(), source.len());
            base.add(rtt_start).cast::<u32>().write(7);
            base.add(data_start)
                .copy_from_nonoverlapping(request.data.as_ptr(), PAYLOAD_LEN);
        }
        assert_eq!(
            request.read(target, 1).unwrap(),
            Some(Duration::from_millis(7))
        );
        let other = "[2001:db8::2]:0".parse().unwrap();
        assert_eq!(request.read(other, 1).unwrap(), None);
        // SAFETY: 最后一字节在缓冲区内，且无系统操作借用。
        unsafe { base.add(data_start + PAYLOAD_LEN - 1).write(2) };
        assert_eq!(request.read(target, 1).unwrap(), None);
    }

    #[test]
    fn distinguishes_ip_helper_failure_from_timeout() {
        assert!(status(IP_REQ_TIMED_OUT).is_ok());
        assert!(status(IP_GENERAL_FAILURE)
            .unwrap_err()
            .to_string()
            .contains("11050"));
    }
}
