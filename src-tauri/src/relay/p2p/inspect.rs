//! 프레임 검사기 — 중계(서버)로 나가는 바이트에 SDP·후보·p2p 메시지 평문이 0건인지(시험 전용).
//! 웹소켓 텍스트 전체와 그 안 `d` 를 base64 로 푼 바이트 둘 다 본다.

/// 평문이면 반드시 나오는 문자열들(SDP 속성·후보 줄·Noise 안의 p2p 메서드 이름·데이터 채널 라벨).
pub const MARKERS: &[&str] = &[
    "a=fingerprint",
    "candidate:",
    "ice-ufrag",
    "ice-pwd",
    "m=application",
    "webrtc-datachannel",
    "p2p_offer",
    "p2p_answer",
    "p2p_cand",
    "p2p_close",
    "conoti-ai/1",
];

pub fn find_markers(bytes: &[u8]) -> Vec<&'static str> {
    MARKERS.iter().copied().filter(|m| bytes.windows(m.len()).any(|w| w == m.as_bytes())).collect()
}

/// 중계로 나갈 웹소켓 텍스트 한 개 — 텍스트 자체와 `d` 를 푼 바이트에서 찾은 표지
pub fn relay_frame_markers(ws_text: &str) -> Vec<&'static str> {
    let mut hits = find_markers(ws_text.as_bytes());
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(ws_text) {
        if let Some(d) = v["d"].as_str().and_then(crate::relay::unb64) {
            hits.extend(find_markers(&d));
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::crypto::{generate_keypair, Initiator, Responder, MODE_CONNECT};

    #[test]
    fn detects_plain_sdp_and_candidates() {
        let sdp = "v=0\r\no=- 1 2 IN IP4 0.0.0.0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=ice-ufrag:abcd\r\na=fingerprint:sha-256 AA:BB\r\n";
        let got = find_markers(sdp.as_bytes());
        for m in ["a=fingerprint", "ice-ufrag", "m=application", "webrtc-datachannel"] {
            assert!(got.contains(&m), "{m}");
        }
        assert_eq!(find_markers(b"candidate:1 1 udp 2122260223 x 1 typ host"), vec!["candidate:"]);
        // d 안에 평문이 든 프레임도 잡는다
        let d = crate::relay::b64(br#"{"m":"p2p_offer"}"#);
        assert_eq!(relay_frame_markers(&format!(r#"{{"t":"d","ch":1,"d":"{d}"}}"#)), vec!["p2p_offer"]);
    }

    /// 평문 JSON 이 Noise 를 거치면 표지가 사라져야 한다(실제 암호문으로 확인).
    #[test]
    fn noise_ciphertext_hides_markers() {
        let desk = generate_keypair().unwrap();
        let cli = generate_keypair().unwrap();
        let mut ini = Initiator::new(&cli.private, &desk.public, &[3; 32], MODE_CONNECT, &[4; 16]).unwrap();
        let m1 = ini.first().unwrap();
        let (_, m2, _ds) = Responder::new(&desk.private, &[3; 32], MODE_CONNECT, &[4; 16]).unwrap().respond(&m1).unwrap();
        let mut cs = ini.finish(&m2).unwrap();
        let plain = br#"{"id":5,"m":"p2p_offer","p":{"sdp":"v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=fingerprint:sha-256 AA\r\na=ice-ufrag:x\r\n"}}"#;
        assert!(!find_markers(plain).is_empty());
        for f in cs.seal(plain).unwrap() {
            assert!(find_markers(&f).is_empty());
            assert!(relay_frame_markers(&format!(r#"{{"t":"d","d":"{}"}}"#, crate::relay::b64(&f))).is_empty());
        }
    }
}
