//! The camera's protobuf messages (package `cam`), generated from `proto/`.
include!(concat!(env!("OUT_DIR"), "/cam.rs"));

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    #[test]
    fn metering_echo_does_not_imply_a_value() {
        for (payload, expected) in [
            (&[8, 46, 18, 0][..], None),
            (&[8, 46, 18, 3, 240, 2, 0], Some(false)),
            (&[8, 46, 18, 3, 240, 2, 1], Some(true)),
        ] {
            let reply = ReadParamsReply::decode(payload).unwrap();
            assert_eq!(reply.keys, [Param::MeteringEnable as i32]);
            assert_eq!(reply.params.unwrap().metering_enable, expected);
        }
    }
}
