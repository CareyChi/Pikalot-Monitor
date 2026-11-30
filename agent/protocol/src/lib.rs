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
