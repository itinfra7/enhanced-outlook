//! 앱 전용 암호화 유틸리티(임시 파일함 7z 패스워드·파일명 암호화, 메모장 서버·로컬 DB 암호화).
//!
//! 패스워드 규칙: 로그인 계정 이메일 소문자 + `-EO` (예: `test@skbroadband.com-EO`).
//! AES-256-GCM 키는 해당 패스워드의 SHA-256 32바이트를 사용한다.

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::state::{AppState, lock};

pub const ENC_PREFIX: &str = "ENC1:";

/// 현재 계정의 암호화 패스워드(`<email>-EO`). 오프라인이어도 로컬 저장소에서 계정 이메일을 추정한다.
pub fn account_password(st: &AppState) -> Result<String, String> {
    let email = lock(&st.me)
        .as_ref()
        .map(|(_, e)| e.clone())
        .or_else(|| st.store.guess_me().ok().flatten())
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.contains('@'))
        .ok_or_else(|| {
            "계정 이메일 정보를 찾을 수 없습니다. 먼저 Outlook에 로그인해 주세요.".to_owned()
        })?;
    Ok(format!("{email}-EO"))
}

pub fn key_from_password(pw: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(pw.as_bytes());
    let d = h.finalize();
    let mut out = [0_u8; 32];
    out.copy_from_slice(&d);
    out
}

pub fn account_key(st: &AppState) -> Result<[u8; 32], String> {
    Ok(key_from_password(&account_password(st)?))
}

/// 평문 문자열을 AES-256-GCM으로 암호화해 `ENC1:<base64url(nonce12 || ct)>`로 반환한다.
pub fn encrypt_str(key: &[u8; 32], plain: &str) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("암호화 키 오류: {e}"))?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain.as_bytes())
        .map_err(|e| format!("암호화 실패: {e}"))?;
    let mut raw = Vec::with_capacity(12 + ct.len());
    raw.extend_from_slice(nonce.as_slice());
    raw.extend_from_slice(&ct);
    Ok(format!("{ENC_PREFIX}{}", URL_SAFE_NO_PAD.encode(&raw)))
}

/// `ENC1:` 접두어가 있으면 복호화하고, 없으면 기존 평문 그대로 반환한다(하위 호환).
pub fn decrypt_str(key: &[u8; 32], stored: &str) -> Result<String, String> {
    let Some(b64) = stored.strip_prefix(ENC_PREFIX) else {
        return Ok(stored.to_owned());
    };
    let raw = URL_SAFE_NO_PAD
        .decode(b64.trim())
        .map_err(|e| format!("암호문 디코딩 실패: {e}"))?;
    if raw.len() < 12 + 16 {
        return Err("암호문 길이가 잘못됐습니다".into());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("복호화 키 오류: {e}"))?;
    let nonce = Nonce::from_slice(&raw[..12]);
    let pt = cipher
        .decrypt(nonce, &raw[12..])
        .map_err(|_| "복호화 실패(계정이 다르거나 데이터가 손상됨)".to_owned())?;
    String::from_utf8(pt).map_err(|e| format!("복호화 UTF-8 오류: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_round_trip() {
        let key = key_from_password("test@skbroadband.com-EO");
        let other = key_from_password("other@skbroadband.com-EO");
        for sample in ["", "제목 테스트", "여러 줄\n메모 내용 🔒 12345"] {
            let enc = encrypt_str(&key, sample).unwrap();
            assert!(enc.starts_with(ENC_PREFIX));
            assert!(!enc.contains("테스트"));
            assert_eq!(decrypt_str(&key, &enc).unwrap(), sample);
            assert!(decrypt_str(&other, &enc).is_err());
        }
        // 기존 평문 하위 호환
        assert_eq!(
            decrypt_str(&key, "기존 평문 메모").unwrap(),
            "기존 평문 메모"
        );
    }
}
