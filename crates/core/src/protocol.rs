//! Framing shared with firmware/src/link.h:  A5 5A | type | seq | len u32le | payload | crc32le
pub mod msg {
    pub const HELLO: u8 = 0x01; pub const GET_INFO: u8 = 0x02; pub const WIFI_SCAN: u8 = 0x03; pub const WIFI_SET: u8 = 0x04;
    pub const FRAME: u8 = 0x05; pub const SCENES: u8 = 0x06; pub const SHOW: u8 = 0x07; pub const PING: u8 = 0x08;
    pub const SETTINGS: u8 = 0x09; pub const IDENTIFY: u8 = 0x0A; pub const WIFI_FORGET: u8 = 0x0B;
    pub const CONTROLS: u8 = 0x0C; pub const KEY: u8 = 0x0D; pub const SLEEP: u8 = 0x0E;
    pub const ACK: u8 = 0x80; pub const INFO: u8 = 0x81; pub const CHALLENGE: u8 = 0x82; pub const SCAN_RESULT: u8 = 0x83;
    pub const WIFI_RESULT: u8 = 0x84; pub const PONG: u8 = 0x88; pub const EVENT: u8 = 0x90; pub const CONTROL: u8 = 0x91;
}
pub const MAX_PAYLOAD: usize = 32768;

pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = !0u32;
    for b in parts.iter().flat_map(|p| p.iter()) {
        c ^= *b as u32;
        for _ in 0..8 { c = (c >> 1) ^ (0xEDB88320 & (c & 1).wrapping_neg()); }
    }
    !c
}

#[derive(Clone, Debug, PartialEq)]
pub struct Packet { pub kind: u8, pub seq: u8, pub body: Vec<u8> }

pub fn encode(kind: u8, seq: u8, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 12);
    v.extend([0xA5, 0x5A, kind, seq]);
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(body);
    let c = crc32(&[&v[2..]]);
    v.extend(c.to_le_bytes());
    v
}

/// Incremental decoder that skips boot chatter and resynchronises after corruption.
#[derive(Default)]
pub struct Decoder { buf: Vec<u8> }
impl Decoder {
    pub fn push(&mut self, data: &[u8]) { self.buf.extend(data); }
    pub fn next(&mut self) -> Option<Packet> {
        loop {
            let start = self.buf.windows(2).position(|w| w == [0xA5, 0x5A]);
            match start {
                Some(n) => { self.buf.drain(..n); }
                None => { let keep = self.buf.last() == Some(&0xA5); self.buf.clear(); if keep { self.buf.push(0xA5); } return None; }
            }
            if self.buf.len() < 8 { return None; }
            let len = u32::from_le_bytes(self.buf[4..8].try_into().unwrap()) as usize;
            if len > MAX_PAYLOAD { self.buf.drain(..2); continue; }
            if self.buf.len() < len + 12 { return None; }
            let crc = u32::from_le_bytes(self.buf[8 + len..12 + len].try_into().unwrap());
            if crc != crc32(&[&self.buf[2..8 + len]]) { self.buf.drain(..2); continue; }
            let p = Packet { kind: self.buf[2], seq: self.buf[3], body: self.buf[8..8 + len].to_vec() };
            self.buf.drain(..12 + len);
            return Some(p);
        }
    }
}

pub fn packbits(d: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let mut run = 1;
        while i + run < d.len() && run < 128 && d[i + run] == d[i] { run += 1; }
        if run >= 2 { out.push((1 - run as i32) as i8 as u8); out.push(d[i]); i += run; continue; }
        let s = i;
        while i < d.len() && i - s < 128 && !(i + 2 < d.len() && d[i] == d[i + 1] && d[i] == d[i + 2]) { i += 1; }
        out.push((i - s - 1) as u8);
        out.extend(&d[s..i]);
    }
    out
}

/// FRAME payload: scene, flags (bit1 = full refresh), encoding, pixels.
pub fn frame_body(scene: u8, full: bool, bits: &[u8]) -> Vec<u8> {
    let pk = packbits(bits);
    let (enc, data) = if pk.len() < bits.len() { (1, pk.as_slice()) } else { (0, bits) };
    let mut v = vec![scene, if full { 2 } else { 0 }, enc];
    v.extend(data);
    v
}

/// SLEEP payload: 1, encoding, pixels of the screen to leave up while hibernating; or 0 to wake.
pub fn sleep_body(bits: Option<&[u8]>) -> Vec<u8> {
    let Some(bits) = bits else { return vec![0] };
    let mut v = frame_body(0, true, bits);
    v.drain(..2);
    v.insert(0, 1);
    v
}

pub fn proof(token: &str, nonce: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(token.as_bytes()).unwrap();
    m.update(nonce);
    m.finalize().into_bytes().to_vec()
}

/// Something on a scene the display can select and switch. Rectangles are in panel pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot { pub scene: u8, pub invert: bool, pub id: u32, pub rect: (i32, i32, i32, i32) }
pub const MAX_CONTROLS: usize = 128;

/// CONTROLS payload: challenge, count, then scene, style, id, x, y, w, h for each.
pub fn controls_body(challenge: &[u8; 16], spots: &[Spot]) -> Vec<u8> {
    let mut v = challenge.to_vec();
    let s = &spots[..spots.len().min(MAX_CONTROLS)];
    v.push(s.len() as u8);
    for s in s {
        v.extend([s.scene, s.invert as u8]);
        v.extend(s.id.to_le_bytes());
        for n in [s.rect.0, s.rect.1, s.rect.2, s.rect.3] { v.extend((n as i16).to_le_bytes()); }
    }
    v
}
/// CONTROL payload: id, on, press number, signature. Gives (id, on, number) if the signature holds;
/// `token` is None on the cable, where there is nobody to impersonate.
pub fn read_control(b: &[u8], challenge: &[u8; 16], token: Option<&str>) -> Option<(u32, bool, u32)> {
    use hmac::{Hmac, Mac};
    if b.len() != 41 { return None; }
    if let Some(t) = token {
        let mut m = Hmac::<sha2::Sha256>::new_from_slice(t.as_bytes()).ok()?;
        m.update(challenge); m.update(&b[..9]);
        m.verify_slice(&b[9..]).ok()?;
    }
    Some((u32::from_le_bytes(b[..4].try_into().ok()?), b[4] != 0, u32::from_le_bytes(b[5..9].try_into().ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn unpack(p: &[u8]) -> Vec<u8> {
        let (mut i, mut o) = (0, vec![]);
        while i < p.len() {
            let c = p[i] as i8; i += 1;
            if c >= 0 { let n = c as usize + 1; o.extend(&p[i..i + n]); i += n; } else { o.extend(std::iter::repeat_n(p[i], (1 - c as i32) as usize)); i += 1; }
        }
        o
    }
    #[test] fn packbits_round_trip() {
        let mut seed = 7u32;
        for mode in 0..4 {
            let d: Vec<u8> = (0..26928).map(|i| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                match mode { 0 => 0xFF, 1 => (seed >> 24) as u8, 2 => if seed >> 28 == 0 { 1 } else { 0 }, _ => (i / 3) as u8 } }).collect();
            assert_eq!(unpack(&packbits(&d)), d);
            assert!(frame_body(0, false, &d).len() <= MAX_PAYLOAD);
        }
    }
    #[test] fn crc_matches_standard() { assert_eq!(crc32(&[b"123456789"]), 0xCBF43926); }
    #[test] fn decoder_survives_noise_splits_and_corruption() {
        let good = encode(7, 3, b"hello");
        let mut bad = good.clone(); bad[9] ^= 1;
        let mut s = b"ESP-ROM boot \xA5 junk".to_vec();
        s.extend(&bad); s.extend(&good); s.extend([0xA5]);
        let mut d = Decoder::default();
        let mut got = vec![];
        for b in s { d.push(&[b]); while let Some(p) = d.next() { got.push(p); } }
        assert_eq!(got, vec![Packet { kind: 7, seq: 3, body: b"hello".to_vec() }]);
    }
}
