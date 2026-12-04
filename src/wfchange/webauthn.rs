//! The small part of WebAuthn warte needs to check an owner's approval:
//! ES256 (P-256) credentials only, no attestation, assertions bound to a
//! challenge warte issued. Credentials are never enrolled through warte's
//! API: the enrol page only shows the public key, and the operator adds it to
//! the configuration, so a session that drives the owner's browser cannot add
//! a credential of its own.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ciborium::value::Value;
use sha2::{Digest, Sha256};

/// COSE: kty EC2, alg ES256, crv P-256.
const KTY_EC2: i128 = 2;
const ALG_ES256: i128 = -7;
const CRV_P256: i128 = 1;

/// Flags in authenticator data.
const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_AT: u8 = 0x40;

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|_| "not base64url".to_string())
}

fn int(v: &Value) -> Option<i128> {
    match v {
        Value::Integer(i) => Some(i128::from(*i)),
        _ => None,
    }
}

/// The uncompressed P-256 point (65 bytes, 0x04 || x || y) of a COSE key.
pub fn cose_point(cose: &[u8]) -> Result<Vec<u8>, String> {
    let v: Value = ciborium::from_reader(cose).map_err(|_| "COSE key is not CBOR".to_string())?;
    let Value::Map(m) = v else {
        return Err("COSE key is not a map".into());
    };
    let field = |k: i128| {
        m.iter()
            .find(|(key, _)| int(key) == Some(k))
            .map(|(_, v)| v)
    };
    if field(1).and_then(int) != Some(KTY_EC2)
        || field(3).and_then(int) != Some(ALG_ES256)
        || field(-1).and_then(int) != Some(CRV_P256)
    {
        return Err("only ES256 P-256 keys are accepted".into());
    }
    let coord = |k| match field(k) {
        Some(Value::Bytes(b)) if b.len() == 32 => Ok(b.clone()),
        _ => Err("COSE key coordinate missing".to_string()),
    };
    let mut p = vec![0x04];
    p.extend(coord(-2)?);
    p.extend(coord(-3)?);
    Ok(p)
}

/// From a registration's attestation object: (credential id, COSE public key).
/// The attestation statement is ignored; the operator decides trust by adding
/// the key to the configuration.
pub fn registration(attestation_object: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let v: Value = ciborium::from_reader(attestation_object)
        .map_err(|_| "attestation object is not CBOR".to_string())?;
    let Value::Map(m) = v else {
        return Err("attestation object is not a map".into());
    };
    let ad = m
        .iter()
        .find(|(k, _)| matches!(k, Value::Text(t) if t == "authData"))
        .and_then(|(_, v)| match v {
            Value::Bytes(b) => Some(b.clone()),
            _ => None,
        })
        .ok_or("authData missing")?;
    if ad.len() < 55 || ad[32] & FLAG_AT == 0 {
        return Err("no attested credential data".into());
    }
    let n = u16::from_be_bytes([ad[53], ad[54]]) as usize;
    let id = ad
        .get(55..55 + n)
        .ok_or("credential id cut short")?
        .to_vec();
    let rest = &ad[55 + n..];
    // The COSE key is the first CBOR item in the rest; extensions may follow.
    let mut cur = std::io::Cursor::new(rest);
    let key: Value =
        ciborium::from_reader(&mut cur).map_err(|_| "COSE key unreadable".to_string())?;
    let mut cose = Vec::new();
    ciborium::into_writer(&key, &mut cose).map_err(|_| "COSE key unwritable".to_string())?;
    cose_point(&cose)?;
    Ok((id, cose))
}

/// What the browser returned for navigator.credentials.get.
pub struct Assertion<'a> {
    pub client_data_json: &'a [u8],
    pub authenticator_data: &'a [u8],
    pub signature: &'a [u8],
}

/// Checks an assertion against a credential's COSE key, the relying party id,
/// the exact origin and the challenge warte issued. Requires user presence and
/// user verification, and a counter that moved forward when the authenticator
/// keeps one. Returns the new counter.
pub fn verify(
    cose_key: &[u8],
    rp_id: &str,
    origin: &str,
    challenge: &[u8],
    prev_count: u32,
    a: &Assertion<'_>,
) -> Result<u32, String> {
    let cd: serde_json::Value = serde_json::from_slice(a.client_data_json)
        .map_err(|_| "client data is not JSON".to_string())?;
    if cd["type"] != "webauthn.get" {
        return Err("not an assertion".into());
    }
    if cd["challenge"].as_str() != Some(b64(challenge).as_str()) {
        return Err("challenge does not match".into());
    }
    if cd["origin"].as_str() != Some(origin) {
        return Err("origin does not match".into());
    }
    if cd["crossOrigin"].as_bool() == Some(true) {
        return Err("cross-origin assertion".into());
    }
    let ad = a.authenticator_data;
    if ad.len() < 37 {
        return Err("authenticator data too short".into());
    }
    if ad[..32] != Sha256::digest(rp_id.as_bytes())[..] {
        return Err("relying party does not match".into());
    }
    if ad[32] & FLAG_UP == 0 || ad[32] & FLAG_UV == 0 {
        return Err("user presence and verification are required".into());
    }
    let count = u32::from_be_bytes([ad[33], ad[34], ad[35], ad[36]]);
    if (count != 0 || prev_count != 0) && count <= prev_count {
        return Err("signature counter did not move forward".into());
    }
    let mut signed = ad.to_vec();
    signed.extend_from_slice(&Sha256::digest(a.client_data_json));
    let point = cose_point(cose_key)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, &point)
        .verify(&signed, a.signature)
        .map_err(|_| "signature does not verify".to_string())?;
    Ok(count)
}
