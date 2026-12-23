//! End-to-end encryption of calls. Nookup only relays bytes it cannot read.
use std::collections::HashMap;

use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hkdf::Hkdf;
use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use sha2::Sha256;

pub(crate) struct Crypto {
    slot: u8,
    secret: SecretKey,
    epoch: u8,
    counter: u64,
    key: [u8; 32],
    pairs: HashMap<u8, Aes256Gcm>,
    pubs: HashMap<u8, Vec<u8>>,
    keys: HashMap<u8, HashMap<u8, Aes256Gcm>>,
}

fn random_key() -> [u8; 32] {
    let mut k = [0; 32];
    OsRng.fill_bytes(&mut k);
    k
}
fn cipher(k: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(k.into())
}

type Iv = Nonce<aes_gcm::aead::consts::U12>;
fn nonce(iv: &[u8]) -> Iv {
    let mut n = [0; 12];
    n.copy_from_slice(iv);
    n.into()
}

impl Crypto {
    pub fn new(slot: u8) -> Self {
        Crypto { slot, secret: SecretKey::random(&mut OsRng), epoch: 1, counter: 0, key: random_key(), pairs: HashMap::new(), pubs: HashMap::new(), keys: HashMap::new() }
    }

    /// Our public key, for one participant.
    pub fn announce(&self, to: u8) -> Value {
        json!({ "t": "e2ee", "to": to, "k": "pub", "pub": STANDARD.encode(self.secret.public_key().to_encoded_point(false).as_bytes()) })
    }

    fn share(&self, to: u8) -> Option<Value> {
        let mut iv = [0u8; 12];
        OsRng.fill_bytes(&mut iv);
        let ct = self.pairs.get(&to)?.encrypt(&nonce(&iv), Payload { msg: &self.key, aad: &[self.slot, to, self.epoch] }).ok()?;
        Some(json!({ "t": "e2ee", "to": to, "k": "sk", "epoch": self.epoch, "iv": STANDARD.encode(iv), "ct": STANDARD.encode(ct) }))
    }

    /// Reads a key message. Returns the answer to send, if any.
    pub fn receive(&mut self, m: &Value) -> Option<Value> {
        let from = u8::try_from(m["from"].as_u64()?).ok().filter(|f| *f != self.slot)?;
        let bytes = |k: &str| STANDARD.decode(m[k].as_str()?).ok();
        match m["k"].as_str()? {
            "pub" => {
                let raw = bytes("pub").filter(|p| p.len() == 65)?;
                if self.pubs.get(&from) == Some(&raw) {
                    return None;
                }
                let shared = diffie_hellman(self.secret.to_nonzero_scalar(), PublicKey::from_sec1_bytes(&raw).ok()?.as_affine());
                let mut k = [0; 32];
                Hkdf::<Sha256>::new(Some(&[self.slot.min(from), self.slot.max(from)]), shared.raw_secret_bytes()).expand(b"nookup-call-e2ee-v1", &mut k).ok()?;
                self.pubs.insert(from, raw);
                self.keys.remove(&from);
                self.pairs.insert(from, cipher(&k));
                self.share(from)
            }
            "sk" => {
                let epoch = (m["epoch"].as_u64()? & 255) as u8;
                let (iv, ct) = (bytes("iv").filter(|i| i.len() == 12)?, bytes("ct")?);
                let raw = self.pairs.get(&from)?.decrypt(&nonce(&iv), Payload { msg: &ct, aad: &[from, self.slot, epoch] }).ok()?;
                let per = self.keys.entry(from).or_default();
                per.insert(epoch, cipher(raw.as_slice().try_into().ok()?));
                per.retain(|e, _| epoch.wrapping_sub(*e) <= 3);
                None
            }
            _ => None,
        }
    }

    pub fn forget(&mut self, slot: u8) {
        self.pairs.remove(&slot);
        self.pubs.remove(&slot);
        self.keys.remove(&slot);
    }

    /// Someone left: they must not be able to read what comes next.
    pub fn left(&mut self, slot: u8) -> Vec<Value> {
        self.forget(slot);
        self.epoch = self.epoch.wrapping_add(1);
        self.counter = 0;
        self.key = random_key();
        self.pairs.keys().filter_map(|s| self.share(*s)).collect()
    }

    /// `[header, clear]` becomes `[header, epoch, counter, encrypted]`.
    pub fn seal(&mut self, header: &[u8], data: &[u8]) -> Vec<u8> {
        let mut iv = [0u8; 12];
        iv[4..].copy_from_slice(&self.counter.to_be_bytes());
        self.counter += 1;
        let ct = cipher(&self.key).encrypt(&nonce(&iv), Payload { msg: data, aad: header }).expect("AES-GCM never fails on a frame this small");
        [header, &[self.epoch], &iv[4..], &ct].concat()
    }

    /// `frame` starts with the slot of its sender, then the same layout as `seal`. `hl` is the size of the header, without the slot.
    pub fn open(&self, frame: &[u8], hl: usize) -> Option<Vec<u8>> {
        if frame.len() < 1 + hl + 9 + 17 {
            return None;
        }
        let (header, rest) = (&frame[1..1 + hl], &frame[1 + hl..]);
        let mut iv = [0u8; 12];
        iv[4..].copy_from_slice(&rest[1..9]);
        self.keys.get(&frame[0])?.get(&rest[0])?.decrypt(&nonce(&iv), Payload { msg: &rest[9..], aad: header }).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(from: u8, mut m: Value) -> Value {
        m["from"] = from.into();
        m
    }

    #[test]
    fn two_bots_understand_each_other_and_a_leaver_does_not() {
        let (mut a, mut b) = (Crypto::new(0), Crypto::new(3));
        let (pa, pb) = (a.announce(3), b.announce(0));
        let ka = a.receive(&relay(3, pb)).unwrap();
        let kb = b.receive(&relay(0, pa)).unwrap();
        a.receive(&relay(3, kb));
        b.receive(&relay(0, ka));
        let sealed = a.seal(&[42], b"sound");
        let frame = [&[0u8][..], &sealed].concat();
        assert_eq!(b.open(&frame, 1).unwrap(), b"sound");
        let mut forged = frame.clone();
        forged[1] = 43;
        assert!(b.open(&forged, 1).is_none(), "the header is protected");
        a.left(3);
        let later = [&[0u8][..], &a.seal(&[42], b"secret")].concat();
        assert!(b.open(&later, 1).is_none());
    }
}
