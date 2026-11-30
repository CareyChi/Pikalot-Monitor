use pikalot_protocol::{envelope::Payload, Envelope};
use prost::Message as _;

use super::*;

#[test]
fn excludes_loopback_by_type_and_default_names_unless_explicitly_enabled() {
    for name in [
        "lo0",
        "tun0",
        "docker0",
        "veth2",
        "br-test",
        "vmbr0",
        "vnet2",
        "kube-ipvs0",
        "Meta01",
        "tailscale0",
        "fwpr0",
        "tap0",
    ] {
        assert!(!nic_selected(name, false, &BTreeMap::new()), "{name}");
    }
    let sample = Bytes { up: 1, down: 2 };
    let interfaces = [
        ("renamed", true, sample),
        ("eth0", false, sample),
        ("metawire", false, sample),
        ("veth1", false, sample),
    ];
    assert_eq!(
        nic_totals(interfaces, &BTreeMap::new()),
        Bytes { up: 2, down: 4 }
    );
    let mut allowlist = BTreeMap::from([
        ("renamed".into(), true),
        ("veth1".into(), true),
        ("eth0".into(), false),
        ("METAWIRE".into(), true),
    ]);
    assert_eq!(nic_totals(interfaces, &allowlist), Bytes { up: 2, down: 4 });
    allowlist.values_mut().for_each(|enabled| *enabled = false);
    assert_eq!(nic_totals(interfaces, &allowlist), Bytes::default());
}

#[test]
fn filters_disks_and_keeps_first_device_unless_using_mount_allowlist() {
    let partitions = || {
        [
            ("dev-a", "/var/lib/kubelet/disk", "ext4"),
            ("dev-a", "/first", "EXT4"),
            ("dev-a", "/duplicate", "ext4"),
            ("dev-b", "/other", "fuse.rclone"),
            ("dev-c", "/memory", "tmpfs"),
        ]
        .map(|(device, mount, fs)| Partition {
            device: device.into(),
            mount: mount.into(),
            fs: fs.into(),
        })
    };
    let space = |mount: &Path| match mount.to_str().unwrap() {
        "/first" => Some((100, 60)),
        "/duplicate" => Some((100, 40)),
        "/other" => Some((20, 6)),
        "/memory" => Some((10, 5)),
        "/var/lib/kubelet/disk" => Some((100, 30)),
        "/" => Some((200, 30)),
        _ => None,
    };
    assert_eq!(disk_totals(partitions(), &[], space, None), (120, 66));
    let allowlist = [
        "/first".into(),
        "/duplicate".into(),
        "/memory".into(),
        "/var/lib/kubelet/disk".into(),
    ];
    assert_eq!(
        disk_totals(partitions(), &allowlist, space, None),
        (310, 135)
    );
    assert_eq!(disk_totals([], &[], space, Some(Path::new("/"))), (200, 30));
    assert_eq!(
        disk_totals(
            partitions(),
            &["/missing".into()],
            space,
            Some(Path::new("/"))
        ),
        (0, 0),
    );
}

#[test]
fn totals_are_bytes_and_rates_use_actual_elapsed_time_and_integer_difference() {
    let high = (1 << 54) + 1;
    let previous = Bytes {
        up: high,
        down: 100,
    };
    let current = nic_totals(
        [
            (
                "eth0",
                false,
                Bytes {
                    up: high,
                    down: 100,
                },
            ),
            ("eth1", false, Bytes { up: 3, down: 20 }),
        ],
        &BTreeMap::new(),
    );
    assert_eq!(
        current,
        Bytes {
            up: high + 3,
            down: 120
        }
    );
    assert_eq!(rates(previous, current, 2.5), (1.2, 8.0));
    assert_eq!(rates(current, previous, 2.5), (0.0, 0.0));
}

#[test]
fn unavailable_metrics_are_omitted_on_the_wire_and_measured_zero_is_present() {
    let encoded = Envelope {
        payload: Some(Payload::Metrics(OptionalMetrics::default().into_message())),
    }
    .encode_to_vec();
    // 外层字段 21，内部消息为空。
    assert_eq!(encoded, [0xaa, 0x01, 0x00]);

    let metrics = OptionalMetrics {
        load: Some([0.0, 0.5, 1.0]),
        connections: (None, Some(0)),
        process_count: Some(7),
        temperature: Some(35.5),
    }
    .into_message();
    let decoded = Metrics::decode(metrics.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.tcp_count, None);
    assert_eq!(decoded.udp_count, Some(0));
    assert_eq!(decoded.load1, Some(0.0));
    assert_eq!(decoded.load5, Some(0.5));
    assert_eq!(decoded.load15, Some(1.0));
    assert_eq!(decoded.process_count, Some(7));
    assert_eq!(decoded.temperature, Some(35.5));
}
