include!(concat!(env!("OUT_DIR"), "/pikalot.protocol.rs"));

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    #[test]
    fn optional_zero_and_envelope_round_trip() {
        let message = Envelope {
            payload: Some(envelope::Payload::TaskResult(TaskResult {
                run_id: 42,
                exit_code: Some(0),
                output: vec![0, 255],
                ..Default::default()
            })),
        };
        let bytes = message.encode_to_vec();
        assert_eq!(Envelope::decode(bytes.as_slice()).unwrap(), message);
        assert!(bytes.windows(2).any(|pair| pair == [0x18, 0]));
    }

    #[test]
    fn certificate_verification_preserves_absent_and_false() {
        for verified in [None, Some(false), Some(true)] {
            let certificate = probe_result::Certificate {
                not_after: 2_000_000_000_000,
                issuer: "fixture".into(),
                sha256: "a".repeat(64),
                verified,
            };
            let bytes = certificate.encode_to_vec();
            let decoded = probe_result::Certificate::decode(bytes.as_slice()).unwrap();
            assert_eq!(decoded, certificate);
            assert_eq!(
                bytes.windows(2).any(|pair| pair == [0x20, 0]),
                verified == Some(false)
            );
        }
        let old = probe_result::Certificate::decode(&[0x08, 1][..]).unwrap();
        assert_eq!(old.verified, None);
    }

    #[test]
    fn new_envelope_messages_round_trip_with_expected_tags() {
        let cases = [
            (
                envelope::Payload::ConfigView(ConfigView { request_id: 42 }),
                0xaa,
            ),
            (
                envelope::Payload::ConfigViewData(ConfigViewData {
                    request_id: 42,
                    text: "masked".into(),
                    error: String::new(),
                }),
                0xb2,
            ),
            (
                envelope::Payload::ConfigViewData(ConfigViewData {
                    request_id: 42,
                    text: String::new(),
                    error: "read failed".into(),
                }),
                0xb2,
            ),
            (
                envelope::Payload::ProbeStats(ProbeStats {
                    min_interval_ms: Some(6000),
                    max_interval_ms: Some(9000),
                }),
                0xba,
            ),
        ];
        for (payload, tag) in cases {
            let message = Envelope {
                payload: Some(payload),
            };
            let bytes = message.encode_to_vec();
            assert_eq!(&bytes[..2], &[tag, 0x02]);
            assert_eq!(Envelope::decode(bytes.as_slice()).unwrap(), message);
        }
    }

    #[test]
    fn new_optional_fields_preserve_presence() {
        for value in [None, Some(0), Some(3)] {
            let endpoint = SwitchEndpoint {
                timeout_secs: value,
                ..Default::default()
            };
            let bytes = endpoint.encode_to_vec();
            assert_eq!(SwitchEndpoint::decode(bytes.as_slice()).unwrap(), endpoint);
            assert_eq!(bytes.is_empty(), value.is_none());
        }
        for value in [None, Some(0), Some(6000)] {
            let stats = ProbeStats {
                min_interval_ms: value,
                max_interval_ms: value,
            };
            let bytes = stats.encode_to_vec();
            assert_eq!(ProbeStats::decode(bytes.as_slice()).unwrap(), stats);
            assert_eq!(bytes.is_empty(), value.is_none());
        }
    }

    #[test]
    fn endpoint_request_ids_preserve_presence_and_field_numbers() {
        let switch_endpoint = SwitchEndpoint {
            request_id: Some(42),
            ..Default::default()
        };
        let bytes = switch_endpoint.encode_to_vec();
        assert_eq!(bytes, [0x28, 0x2a]);
        assert_eq!(
            SwitchEndpoint::decode(bytes.as_slice()).unwrap(),
            switch_endpoint
        );

        let switch_endpoint = SwitchEndpoint::default();
        let bytes = switch_endpoint.encode_to_vec();
        assert!(bytes.is_empty());
        assert_eq!(
            SwitchEndpoint::decode(bytes.as_slice()).unwrap(),
            switch_endpoint
        );

        let endpoint_result = EndpointResult {
            request_id: Some(42),
            ..Default::default()
        };
        let bytes = endpoint_result.encode_to_vec();
        assert_eq!(bytes, [0x20, 0x2a]);
        assert_eq!(
            EndpointResult::decode(bytes.as_slice()).unwrap(),
            endpoint_result
        );

        let endpoint_result = EndpointResult::default();
        let bytes = endpoint_result.encode_to_vec();
        assert!(bytes.is_empty());
        assert_eq!(
            EndpointResult::decode(bytes.as_slice()).unwrap(),
            endpoint_result
        );
    }

    #[test]
    fn unknown_enum_and_malformed_frame() {
        let reject = Reject::decode(&[0x08, 0x63][..]).unwrap();
        assert_eq!(reject.reason, 99);
        assert!(Envelope::decode(&[0x0a, 0x02, 0x08][..]).is_err());
        assert!(Envelope::decode(&[0xa2, 0x06, 0][..])
            .unwrap()
            .payload
            .is_none());
    }
}
