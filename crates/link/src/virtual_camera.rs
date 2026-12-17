//! In-memory protocol peer for offline client tests. No USB or network handles.
//! A supported simulation operation is not evidence of firmware support.
use crate::{Link, Msg, Opening, Transport, code::*, pb::*, start, ucd2, wire};
use prost::Message;
use std::{collections::HashMap, io, sync::mpsc::Sender};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Model {
    X4,
    X5,
    X6,
}

pub struct Device {
    model: Model,
    lens: i32,
    recording: bool,
    files: u32,
    seq: u8,
    profiles: HashMap<i32, Params>,
    /// Simulate an acknowledged lens switch that did not take effect.
    pub ignore_lens: bool,
}

impl Device {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            lens: 3,
            recording: false,
            files: 0,
            seq: 0,
            profiles: HashMap::new(),
            ignore_lens: false,
        }
    }

    /// Exchange one complete packet. Reject malformed frames before mutating state.
    pub fn exchange(&mut self, packet: &[u8]) -> Result<Vec<u8>, &'static str> {
        let x6 = self.model == Model::X6;
        if !x6 && packet == wire::SYNC {
            return Ok(wire::SYNC.to_vec());
        }
        let mut reply = Vec::new();
        let (msg, len) = if x6 {
            wire::next_ucd2(packet)
        } else {
            wire::next(packet)
        }
        .map_err(|_| "invalid frame")?
        .ok_or("incomplete frame")?;
        if len != packet.len() {
            return Err("expected one frame");
        }
        match msg {
            wire::Pkt::Other
                if packet == wire::HB || (x6 && packet.len() == 16 && packet[6] == 5) =>
            {
                reply.extend(wire::HB)
            }
            wire::Pkt::Msg {
                code,
                id,
                note: false,
                end: true,
                body,
            } => {
                if packet[if x6 { 14 } else { 9 }] != 2 {
                    return Err("expected protobuf");
                }
                let (status, response) = match self.command(code, body) {
                    Ok(bytes) => (200, bytes),
                    Err(status) => (status, vec![]),
                };
                wire::msg(&mut reply, status, id, true, &response);
            }
            _ => return Err("unsupported frame"),
        }
        if x6 {
            self.seq = ucd2::next_host_seq(self.seq);
            Ok(wire::reframe(&reply, self.seq))
        } else {
            Ok(reply)
        }
    }

    fn command(&mut self, code: u16, b: &[u8]) -> Result<Vec<u8>, u16> {
        let bad = |_: prost::DecodeError| 400u16;
        match code {
            READ_SETTINGS => {
                let q = ReadSettings::decode(b).map_err(bad)?;
                let mut s = Settings::default();
                for key in &q.keys {
                    match key {
                        48 => s.model = format!("Insta360 {:?}", self.model),
                        30 => s.firmware = "offline-sim".into(),
                        11 => {
                            s.battery = Some(Battery {
                                level: 82,
                                scale: 100,
                                power: 0,
                            })
                        }
                        20 => {
                            s.storage = Some(Storage {
                                card: 0,
                                free: 48 << 30,
                                total: 64 << 30,
                                ..Default::default()
                            })
                        }
                        82 => s.lens = self.lens,
                        _ => return Err(501),
                    }
                }
                return Ok(ReadSettingsReply {
                    keys: q.keys,
                    settings: Some(s),
                }
                .encode_to_vec());
            }
            GET_ACTIVE_SENSOR if b.is_empty() => {
                return Ok(ActiveSensor { device: self.lens }.encode_to_vec());
            }
            SET_ACTIVE_SENSOR => {
                let lens = ActiveSensor::decode(b).map_err(bad)?.device;
                if !(1..=3).contains(&lens) {
                    return Err(400);
                }
                // The tested X4 acknowledged a mid-recording cut without switching.
                if !self.ignore_lens && !(self.model == Model::X4 && self.recording) {
                    self.lens = lens;
                }
            }
            READ_PARAMS => {
                let q = ReadParams::decode(b).map_err(bad)?;
                let p = self.profiles.get(&q.profile).copied().unwrap_or_default();
                let mut v = Params::default();
                copy_keys(&q.keys, &p, &mut v)?;
                return Ok(ReadParamsReply {
                    keys: q.keys,
                    params: Some(v),
                }
                .encode_to_vec());
            }
            WRITE_PARAMS => {
                let q = WriteParams::decode(b).map_err(bad)?;
                let mut v = self.profiles.get(&q.profile).copied().unwrap_or_default();
                copy_keys(&q.keys, &q.params.ok_or(400u16)?, &mut v)?;
                self.profiles.insert(q.profile, v);
            }
            CAPTURE_STATUS if b.is_empty() => {
                return Ok(CaptureStatusReply {
                    status: Some(CaptureStatus {
                        state: self.recording as i32,
                        elapsed: 0,
                    }),
                }
                .encode_to_vec());
            }
            START_RECORDING => {
                if StartRecording::decode(b).map_err(bad)?.mode != 1 {
                    return Err(501);
                }
                if self.recording {
                    return Err(409);
                }
                self.recording = true;
            }
            STOP_RECORDING => {
                if StopRecording::decode(b).map_err(bad)?.mode != 1 {
                    return Err(501);
                }
                if !self.recording {
                    return Err(409);
                }
                self.recording = false;
                self.files += 1;
                return Ok(StopRecordingReply {
                    file: Some(VideoFile {
                        uri: format!("/DCIM/Camera01/SIM_{:06}.insv", self.files),
                    }),
                }
                .encode_to_vec());
            }
            TAKE_PHOTO if b.is_empty() => {
                if self.recording {
                    return Err(409);
                }
                self.files += 1;
                return Ok(TakePhotoReply {
                    photo: Some(PhotoFile {
                        uri: format!("/DCIM/Camera01/SIM_{:06}.insp", self.files),
                        size: 0,
                    }),
                }
                .encode_to_vec());
            }
            _ => return Err(501),
        }
        Ok(vec![])
    }

    /// Exercise the normal link worker, including framing, sync and transaction matching.
    pub fn open(self) -> Opening {
        let x6 = self.model == Model::X6;
        let mut opening = start(
            move |tx, _| {
                Ok(Peer {
                    tx,
                    device: self,
                    seq: 0,
                })
            },
            None,
        );
        if let Some((c, _)) = &mut opening.c {
            if x6 {
                c.1 = Transport::X6Usb;
            }
        }
        opening
    }
}

fn copy_keys(keys: &[i32], p: &Params, v: &mut Params) -> Result<(), u16> {
    for key in keys {
        match key {
            7 => v.ev = p.ev,
            24 => v.iso_max = p.iso_max,
            26 => v.timer = p.timer,
            31 => v.resolution = p.resolution,
            33 => v.fov = p.fov,
            35 => v.color_mode = p.color_mode,
            39 => v.white_balance = p.white_balance,
            _ => return Err(501),
        }
    }
    Ok(())
}

struct Peer {
    tx: Sender<Msg>,
    device: Device,
    seq: u8,
}
impl Link for Peer {
    fn ucd2(&self) -> bool {
        self.device.model == Model::X6
    }
    fn send(&mut self, p: &[u8]) -> io::Result<()> {
        let framed;
        let data = if self.ucd2() {
            self.seq = ucd2::next_host_seq(self.seq);
            framed = wire::reframe(p, self.seq);
            &framed[..]
        } else {
            p
        };
        let r = self
            .device
            .exchange(data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.tx
            .send(Msg::Rx(r))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
    fn http_open(&mut self, _: u32, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn http_ack(&mut self, _: u32, _: u64) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn http_close(&mut self, _: u32) -> io::Result<()> {
        Ok(())
    }
    fn busy(&self) -> bool {
        false
    }
    fn host(&self) -> &str {
        "offline.invalid"
    }
    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_sessions() {
        for model in [Model::X4, Model::X5, Model::X6] {
            let (c, _events) = Device::new(model).open().wait().unwrap();
            let s = c
                .settings(&[
                    Setting::Model,
                    Setting::Firmware,
                    Setting::Battery,
                    Setting::Storage,
                ])
                .wait()
                .unwrap();
            assert_eq!(s.model, format!("Insta360 {model:?}"));
            assert_eq!(s.battery.unwrap().level, 82);
            assert_eq!(c.is_x6(), model == Model::X6);
            c.set_active_sensor(Lens::Front).wait().unwrap();
            assert_eq!(c.active_sensor().wait().unwrap().device, 1);
            c.start_capture(RecordMode::Normal).wait().unwrap();
            assert!(c.start_capture(RecordMode::Normal).wait().is_err());
            c.set_active_sensor(Lens::Rear).wait().unwrap();
            assert_eq!(
                c.active_sensor().wait().unwrap().device,
                if model == Model::X4 { 1 } else { 2 }
            );
            assert_eq!(c.capture_status().wait().unwrap().state, 1);
            assert!(
                c.stop_capture(RecordMode::Normal)
                    .wait()
                    .unwrap()
                    .uri
                    .ends_with(".insv")
            );
            assert_eq!(c.capture_status().wait().unwrap().state, 0);
            c.close().wait().unwrap();
        }
    }
    #[test]
    fn lost_change_and_rejected_frames() {
        let mut d = Device::new(Model::X6);
        let mut m = wire::message_header(SET_ACTIVE_SENSOR, 123, true).to_vec();
        m.extend([8, 1]);
        let p = ucd2::encode(4, 1, &m);
        let mut corrupt = p.clone();
        corrupt[7] ^= 1;
        assert!(d.exchange(&corrupt).is_err());
        assert!(d.exchange(&[p.clone(), p.clone()].concat()).is_err());
        assert_eq!(d.lens, 3);
        d.ignore_lens = true;
        let reply = d.exchange(&p).unwrap();
        assert!(matches!(
            ucd2::decode(&reply),
            Ok(ucd2::Packet::Message {
                code: 200,
                id: 123,
                ..
            })
        ));
        assert_eq!(d.lens, 3);
        d.ignore_lens = false;
        d.exchange(&p).unwrap();
        assert_eq!(d.lens, 1);
    }
    #[test]
    fn atomic_profile_settings() {
        let mut d = Device::new(Model::X5);
        let write = |keys, ev| {
            WriteParams {
                keys,
                params: Some(Params {
                    ev,
                    ..Default::default()
                }),
                profile: 6,
            }
            .encode_to_vec()
        };
        d.command(WRITE_PARAMS, &write(vec![7], -3)).unwrap();
        assert_eq!(d.command(WRITE_PARAMS, &write(vec![7, 999], 9)), Err(501));
        let read = |d: &mut Device, profile| {
            let b = d
                .command(
                    READ_PARAMS,
                    &ReadParams {
                        keys: vec![7],
                        profile,
                    }
                    .encode_to_vec(),
                )
                .unwrap();
            ReadParamsReply::decode(&*b).unwrap().params.unwrap().ev
        };
        assert_eq!(read(&mut d, 6), -3);
        assert_eq!(read(&mut d, 16), 0);
        d.command(WRITE_PARAMS, &write(vec![7], 0)).unwrap();
        assert_eq!(read(&mut d, 6), 0);
        assert_eq!(d.command(ERASE, &[]), Err(501));
    }
}
