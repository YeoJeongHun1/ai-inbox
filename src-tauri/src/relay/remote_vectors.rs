//! `docs/remote-vectors.json` — 계정 연결·허가증 기준값(서버·폰·웹 구현이 바이트 단위로 대조한다 — 형식 설명은 docs/REMOTE.md).
//!
//! - [`build`] 가 문서 전체를 시험 전용 시드에서 **글자 그대로** 다시 만들고, 파일과 바이트가 같은지 본다(바뀌면 실패).
//! - 허가증 사례마다 실제 검증기([`Verifier`])를 돌려 **손으로 적은** 기대값(`expect`)과 맞춘다 — 기대값을 검증기에서 뽑지 않는다.
//! - 파일을 새로 쓸 때만: `AI_INBOX_WRITE_VECTORS=1 cargo test write_remote_vectors -- --ignored` (그 뒤 사람이 diff 를 본다)
//!
//! 시드는 모두 `SHA-256("ai-inbox remote-vectors v1 — 시험 전용 / <이름>")` — **실제 서버 키·계정이 아니다.** 키 이름(`kid`)도
//! 운영처럼 보이지 않게 `test-1`·`test-2`. 이 시험 키가 운영·개발 고정 키 자리에 들어가면 빌드(`permit::VECTOR_TEST_KEYS`
//! 상수 단언)와 시험([`pinned_slots_never_hold_vector_test_keys`])이 실패한다. 파일을 바꾼 이유는 docs/REMOTE.md 의 변경 이력 표.

use base64::Engine;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::account;
use super::approve::{self, Purpose};
use super::permit::{b64url, epk_of, signing_input, Check, KeyRing, PermitCtx, Reject, TestSigner, Verifier};
use super::{crypto, hex, names, transport};

const FILE: &str = include_str!("../../../docs/remote-vectors.json");
const LABEL: &str = "ai-inbox remote-vectors v1 — 시험 전용";

fn seed(tag: &str) -> [u8; 32] {
    Sha256::digest(format!("{LABEL} / {tag}").as_bytes()).into()
}

const ENV_ID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D";
const CID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4E";
const OTHER_ULID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4F";
const ACCT: &str = "0a1b2c3d4e5f6a7b";
const IAT: i64 = 1_800_000_000;

struct Fix {
    k1: TestSigner,
    k2: TestSigner,
    evil: TestSigner,
    env_sk: [u8; 32],
    env_pub: [u8; 32],
    cpk: [u8; 32],
}

fn fix() -> Fix {
    let env_sk = seed("env-static");
    let cli_sk = seed("client-static");
    Fix {
        k1: TestSigner::from_seed("test-1", &seed("permit-test-key-1")),
        k2: TestSigner::from_seed("test-2", &seed("permit-test-key-2")),
        // 공격자 — 같은 kid, 다른 키(서명 키 바꿔치기)
        evil: TestSigner::from_seed("test-1", &seed("permit-test-key-attacker")),
        env_pub: crypto::public_of(&env_sk).unwrap(),
        env_sk,
        cpk: crypto::public_of(&cli_sk).unwrap(),
    }
}

/// 기본 payload(키 순서 고정). `over` 는 같은 자리를 바꾸거나 뒤에 더하고, 값이 null 이면 그 키를 뺀다
fn payload(f: &Fix, jti: &str, over: Value) -> String {
    let mut m: Map<String, Value> = json!({
        "v": 1, "kid": "test-1", "jti": b64url(&seed(&format!("jti/{jti}"))[..16]), "iat": IAT, "exp": IAT + 60,
        "acct": ACCT, "env": ENV_ID, "epk": b64url(&epk_of(&f.env_pub)), "cid": CID, "cpk": b64url(&f.cpk),
        "pur": "connect", "cap": "reply", "p2p": 1
    })
    .as_object()
    .unwrap()
    .clone();
    for (k, v) in over.as_object().unwrap() {
        if v.is_null() {
            m.remove(k);
        } else {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m).to_string()
}

fn std_nopad(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(b)
}

/// 서명된 사례 하나 — payload 바이트·서명 입력·서명·허가증을 모두 싣는다
fn signed(name: &str, note: &str, signer: &TestSigner, payload: &[u8], check: Value, expect: Value) -> Value {
    let permit = signer.sign_bytes(payload);
    let sig = permit.rsplit('.').next().unwrap().to_string();
    let mut c = json!({"name": name, "note": note});
    match std::str::from_utf8(payload) {
        Ok(s) => c["payload"] = json!(s),
        Err(_) => c["payload_hex"] = json!(hex(payload)),
    }
    c["signing_input_hex"] = json!(hex(&signing_input(payload)));
    c["sig_b64url"] = json!(sig);
    c["permit"] = json!(permit);
    c["check"] = check;
    c["expect"] = expect;
    c
}

/// 서명된 허가증 문자열을 손본 사례(인코딩 오류 등)
fn raw(name: &str, note: &str, permit: String, check: Value, expect: Value) -> Value {
    json!({"name": name, "note": note, "permit": permit, "check": check, "expect": expect})
}

fn check(purpose: &str, now: i64, offset: Option<i64>) -> Value {
    let mut c = json!({"purpose": purpose, "now": now, "offset": offset});
    if purpose == "connect" {
        c["device_cid"] = json!(CID);
    }
    c
}

fn rej(code: &str) -> Value {
    json!({"ok": false, "reject": code})
}

fn ok(cap: &str, p2p: bool) -> Value {
    json!({"ok": true, "cid": CID, "acct": ACCT, "cap": cap, "p2p": p2p})
}

fn permit_cases(f: &Fix) -> Vec<Value> {
    let now = IAT + 10;
    let conn = || check("connect", now, Some(0));
    let p = |jti: &str, over: Value| payload(f, jti, over);
    let base = p("base", json!({}));
    let base_permit = f.k1.sign_bytes(base.as_bytes());
    let parts: Vec<&str> = base_permit.split('.').collect();
    let (pp, ps) = (parts[1].to_string(), parts[2].to_string());
    let sig_bytes = super::permit::b64url_strict(&ps).unwrap();
    let pay_bytes = super::permit::b64url_strict(&pp).unwrap();
    // 표준 b64 문자(+ /): 서명(없으면 payload)을 표준 알파벳으로 — 실제로 글자가 달라지는 쪽을 쓴다
    let std_permit = if std_nopad(&sig_bytes) != ps {
        format!("cp1.{pp}.{}", std_nopad(&sig_bytes))
    } else {
        assert_ne!(std_nopad(&pay_bytes), pp, "시드를 바꿔 -·_ 가 들어가게 하라");
        format!("cp1.{}.{ps}", std_nopad(&pay_bytes))
    };
    // 남는 비트: 마지막 글자(4비트가 0 이어야 함)의 낮은 비트를 켠다
    let mut nc = ps.clone().into_bytes();
    let alpha = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let last = alpha.iter().position(|c| *c == *nc.last().unwrap()).unwrap();
    *nc.last_mut().unwrap() = alpha[last | 1];
    let noncanon = String::from_utf8(nc).unwrap();
    let mut flipped = sig_bytes.clone();
    flipped[10] ^= 0x01;
    // 서명 뒤 payload 를 바꿈(cap reply → manage), 서명은 그대로
    let tampered = String::from_utf8(pay_bytes.clone()).unwrap().replace("\"cap\":\"reply\"", "\"cap\":\"manage\"");
    let dup = p("dup", json!({})).replacen("\"cap\":\"reply\"", "\"cap\":\"reply\",\"cap\":\"manage\"", 1);
    let dup_nested = p("dup-nested", json!({})).replacen("\"p2p\":1", "\"p2p\":1,\"x_ext\":{\"a\":1,\"a\":2}", 1);
    let float_iat = p("float", json!({})).replacen(&format!("\"iat\":{IAT}"), &format!("\"iat\":{IAT}.0"), 1);
    // 상한 경계: payload 정확히 768·769바이트(모르는 필드 pad 로 맞춘다) · 전체 글자 상한 + 1
    let sized = |tag: &str, n: usize| -> Vec<u8> {
        let empty = p(tag, json!({"pad": ""})).len();
        let out = p(tag, json!({"pad": "x".repeat(n - empty)})).into_bytes();
        assert_eq!(out.len(), n);
        out
    };
    let (p768, p769) = (sized("768", super::permit::MAX_PAYLOAD), sized("769", super::permit::MAX_PAYLOAD + 1));
    let too_long = format!("cp1.{}.{ps}", "A".repeat(super::permit::MAX_PERMIT + 1 - 5 - ps.len()));
    assert_eq!(too_long.len(), super::permit::MAX_PERMIT + 1);
    // 이모지 이름을 \u 서로게이트 쌍으로 이스케이프한 같은 내용(서버가 ensure_ascii 로 직렬화했을 때)
    let emoji_escaped = {
        let raw = p("emoji-esc", json!({"pur": "link", "cap": "manage", "p2p": 0, "ck": "desktop", "cc": "KR", "nm": "😀".repeat(40)}));
        let esc: String = raw.chars().map(|c| if c.is_ascii() { c.to_string() } else { c.encode_utf16(&mut [0u16; 2]).iter().map(|u| format!("\\u{u:04x}")).collect() }).collect();
        assert!(esc.is_ascii() && esc.len() > super::permit::MAX_PAYLOAD);
        esc.into_bytes()
    };
    let mut bad_utf8 = p("utf8", json!({"nm": "AB"})).into_bytes();
    let at = bad_utf8.windows(4).position(|w| w == b"\"AB\"").unwrap();
    bad_utf8[at + 1] = 0xff;

    vec![
        // ── 통과 ──
        signed("connect_ok", "접속 허가증(connect) — 기기 cid 와 같다", &f.k1, base.as_bytes(), conn(), ok("reply", true)),
        signed(
            "link_ok_with_hints",
            "새 기기(link) — ck·cc·nm 은 표시 힌트로만",
            &f.k1,
            p("link", json!({"pur": "link", "cap": "manage", "p2p": 0, "ck": "phone", "cc": "KR", "nm": "민지의 iPhone"})).as_bytes(),
            check("link", now, Some(0)),
            json!({"ok": true, "cid": CID, "acct": ACCT, "cap": "manage", "p2p": false, "ck": "phone", "cc": "KR", "nm": "민지의 iPhone"}),
        ),
        signed("claim_ok", "QR 기기 → 계정 기기(claim) — 기기 cid 가 없어야", &f.k1, p("claim", json!({"pur": "claim"})).as_bytes(), check("claim", now, Some(0)), ok("reply", true)),
        signed(
            "unknown_fields_ignored",
            "모르는 필드는 무시(값이 객체·null 이어도)",
            &f.k1,
            p("unknown", json!({"x_future": {"a": [1, 2]}, "zz": null})).replacen("\"p2p\":1", "\"p2p\":1,\"zz\":null", 1).as_bytes(),
            conn(),
            ok("reply", true),
        ),
        signed("next_key_ok", "회전용 다음 키 자리(kid test-2)도 받는다", &f.k2, p("next", json!({"kid": "test-2"})).as_bytes(), conn(), ok("reply", true)),
        signed("clock_late_edge_ok", "오프셋을 알면 여유 30초 — now = exp + 30", &f.k1, p("late-edge", json!({})).as_bytes(), check("connect", IAT + 90, Some(0)), ok("reply", true)),
        signed("clock_early_edge_ok", "now = iat − 30", &f.k1, p("early-edge", json!({})).as_bytes(), check("connect", IAT - 30, Some(0)), ok("reply", true)),
        signed("no_offset_late_edge_ok", "오프셋을 모르면 여유 120초 — now = exp + 120", &f.k1, p("no-offset-edge", json!({})).as_bytes(), check("connect", IAT + 180, None), ok("reply", true)),
        signed(
            "offset_corrects_pc_clock",
            "PC 시계가 한 시간 늦어도 ready.now 오프셋(+3600)으로 맞춘다",
            &f.k1,
            p("offset", json!({})).as_bytes(),
            check("connect", IAT + 10 - 3600, Some(3600)),
            ok("reply", true),
        ),
        {
            let mut c = signed("replay", "같은 허가증을 두 번 — 두 번째는 jti 재사용", &f.k1, p("replay", json!({})).as_bytes(), conn(), ok("reply", true));
            c["then"] = json!({"expect": rej("replay")});
            c
        },
        // ── 형식(format) ──
        raw("padded_payload", "b64url 패딩 `=` 거절", format!("cp1.{pp}=.{ps}"), conn(), rej("format")),
        raw("padded_sig", "서명 패딩 `==` 거절", format!("cp1.{pp}.{ps}=="), conn(), rej("format")),
        raw("standard_b64_alphabet", "표준 b64 문자(+ /) 거절", std_permit, conn(), rej("format")),
        raw("noncanonical_trailing_bits", "남는 비트가 0 이 아닌 비정규 인코딩 거절", format!("cp1.{pp}.{noncanon}"), conn(), rej("format")),
        raw("wrong_tag", "앞머리 cp1 아님", format!("cp2.{pp}.{ps}"), conn(), rej("format")),
        raw("extra_part", "점으로 나뉜 조각이 셋이 아님", format!("{base_permit}.AA"), conn(), rej("format")),
        raw("too_long", "전체 1,116자 = 상한(1,115 = 3+1+b64url(768B) 1,024+1+b64url(64B) 86) + 1 — 풀기 전에 거절", too_long, conn(), rej("format")),
        signed("payload_768_ok", "payload 정확히 768바이트(상한) — 통과. 허가증 전체는 1,115자", &f.k1, &p768, conn(), ok("reply", true)),
        signed("payload_769", "payload 769바이트 — 상한 + 1 바이트", &f.k1, &p769, conn(), rej("format")),
        signed(
            "link_emoji_nm_utf8_ok",
            "이모지 40자 이름(코드포인트 40개 — 상한) · 모든 선택 필드 — UTF-8 원문 직렬화면 495바이트로 통과",
            &f.k1,
            p("emoji", json!({"pur": "link", "cap": "manage", "p2p": 0, "ck": "desktop", "cc": "KR", "nm": "😀".repeat(40)})).as_bytes(),
            check("link", now, Some(0)),
            json!({"ok": true, "cid": CID, "acct": ACCT, "cap": "manage", "p2p": false, "ck": "desktop", "cc": "KR", "nm": "😀".repeat(40)}),
        ),
        signed(
            "link_emoji_nm_escaped_over_768",
            "같은 내용(jti 만 다름)을 \\u 이스케이프(파이썬 json.dumps 기본값 ensure_ascii)로 직렬화하면 815바이트 — 상한 초과로 거절. 서버는 UTF-8 원문으로 직렬화한다",
            &f.k1,
            &emoji_escaped,
            check("link", now, Some(0)),
            rej("format"),
        ),
        raw("sig_63_bytes", "서명 길이 64바이트 아님", format!("cp1.{pp}.{}", b64url(&sig_bytes[..63])), conn(), rej("format")),
        signed("duplicate_key", "중복 키(cap 두 번) 거절", &f.k1, dup.as_bytes(), conn(), rej("format")),
        signed("duplicate_key_nested", "모르는 필드 안의 중복 키도 거절", &f.k1, dup_nested.as_bytes(), conn(), rej("format")),
        signed("type_iat_string", "타입 틀림(iat 문자열)", &f.k1, p("type", json!({"iat": IAT.to_string()})).as_bytes(), conn(), rej("format")),
        signed("float_iat", "정수 자리에 실수(1800000000.0)", &f.k1, float_iat.as_bytes(), conn(), rej("format")),
        signed("missing_cpk", "필수 필드 누락", &f.k1, p("missing", json!({"cpk": null})).as_bytes(), conn(), rej("format")),
        signed("not_object", "payload 가 JSON 객체 아님", &f.k1, b"[1]", conn(), rej("format")),
        signed("trailing_garbage", "JSON 뒤에 남는 글자", &f.k1, format!("{} x", p("trail", json!({}))).as_bytes(), conn(), rej("format")),
        signed("invalid_utf8", "UTF-8 이 아닌 바이트", &f.k1, &bad_utf8, conn(), rej("format")),
        signed("bad_cap", "cap 값 범위 밖", &f.k1, p("cap", json!({"cap": "admin"})).as_bytes(), conn(), rej("format")),
        signed("bad_p2p", "p2p 는 0·1 만", &f.k1, p("p2p", json!({"p2p": 2})).as_bytes(), conn(), rej("format")),
        signed("bad_cc", "cc 는 대문자 2자", &f.k1, p("cc", json!({"cc": "kr"})).as_bytes(), conn(), rej("format")),
        signed("long_nm", "nm 은 코드포인트 40개까지", &f.k1, p("nm", json!({"nm": "가".repeat(41)})).as_bytes(), conn(), rej("format")),
        signed("short_jti", "jti 는 16바이트", &f.k1, p("jti15", json!({"jti": b64url(&[1u8; 15])})).as_bytes(), conn(), rej("format")),
        signed("bad_env_ulid", "env 는 ULID(대문자 Crockford 26자)", &f.k1, p("ulid", json!({"env": ENV_ID.to_lowercase()})).as_bytes(), conn(), rej("format")),
        // ── 판·키·서명 ──
        signed("version_2", "v != 1", &f.k1, p("v2", json!({"v": 2})).as_bytes(), conn(), rej("version")),
        signed("unknown_kid", "고정 키에 없는 kid", &f.k1, p("kid", json!({"kid": "test-9"})).as_bytes(), conn(), rej("kid")),
        raw("bad_sig_bitflip", "서명 한 비트 바꿈", format!("cp1.{pp}.{}", b64url(&flipped)), conn(), rej("sig")),
        signed("key_swap", "같은 kid 를 단 다른 키의 서명(서명 키 바꿔치기)", &f.evil, p("evil", json!({})).as_bytes(), conn(), rej("sig")),
        raw("tampered_payload", "서명 뒤 payload 의 cap 을 올림(reply → manage)", format!("cp1.{}.{ps}", b64url(tampered.as_bytes())), conn(), rej("sig")),
        // ── 시계 ──
        signed("lifetime_61", "exp − iat = 61", &f.k1, p("life61", json!({"exp": IAT + 61})).as_bytes(), conn(), rej("lifetime")),
        signed("lifetime_0", "exp − iat = 0", &f.k1, p("life0", json!({"exp": IAT})).as_bytes(), conn(), rej("lifetime")),
        signed("lifetime_negative", "exp < iat", &f.k1, p("life-neg", json!({"exp": IAT - 1})).as_bytes(), conn(), rej("lifetime")),
        signed("expired_late", "now = exp + 31(오프셋 있음)", &f.k1, p("late", json!({})).as_bytes(), check("connect", IAT + 91, Some(0)), rej("expired")),
        signed("future_iat", "now = iat − 31(미래 iat)", &f.k1, p("future", json!({})).as_bytes(), check("connect", IAT - 31, Some(0)), rej("expired")),
        signed("no_offset_late", "오프셋 없음 — now = exp + 121", &f.k1, p("no-offset-late", json!({})).as_bytes(), check("connect", IAT + 181, None), rej("expired")),
        signed("pc_clock_wrong_without_offset", "PC 시계가 한 시간 늦고 오프셋을 모름", &f.k1, p("clock-wrong", json!({})).as_bytes(), check("connect", IAT + 10 - 3600, None), rej("expired")),
        // ── 대상(다른 환경·기기용) ──
        signed("other_env", "다른 환경", &f.k1, p("env", json!({"env": OTHER_ULID})).as_bytes(), conn(), rej("env")),
        signed("wrong_epk", "환경 공개키 해시가 이 PC 것이 아님", &f.k1, p("epk", json!({"epk": b64url(&[0u8; 16])})).as_bytes(), conn(), rej("env_key")),
        signed("other_account", "다른 계정", &f.k1, p("acct", json!({"acct": "ffffffffffffffff"})).as_bytes(), conn(), rej("account")),
        signed("other_client_key", "cpk 가 Noise 상대 정적키가 아님", &f.k1, p("cpk", json!({"cpk": b64url(&[0x42; 32])})).as_bytes(), conn(), rej("client_key")),
        signed("purpose_mismatch", "link 허가증을 접속(connect)에", &f.k1, p("pur", json!({"pur": "link"})).as_bytes(), conn(), rej("purpose")),
        signed("connect_cid_mismatch", "접속 허가증의 cid 가 그 기기 cid 와 다름", &f.k1, p("cid", json!({"cid": OTHER_ULID})).as_bytes(), conn(), rej("client")),
        signed(
            "claim_device_has_cid",
            "claim 은 cid 가 없는 QR 기기만",
            &f.k1,
            p("claim-cid", json!({"pur": "claim"})).as_bytes(),
            json!({"purpose": "claim", "now": now, "offset": 0, "device_cid": CID}),
            rej("client"),
        ),
        signed(
            "device_permit_acct_mismatch",
            "기기에 남은 검증된 계정과 다름(PC 가 다른 계정에 다시 묶인 경우)",
            &f.k1,
            p("dev-acct", json!({})).as_bytes(),
            json!({"purpose": "connect", "now": now, "offset": 0, "device_cid": CID, "device_permit_acct": "ffffffffffffffff"}),
            rej("account"),
        ),
    ]
}

fn pop_vector(f: &Fix) -> Value {
    let srv_sk = seed("server-ephemeral");
    let srv_pub = crypto::public_of(&srv_sk).unwrap();
    let challenge = seed("challenge");
    let dh = account::x25519(&f.env_sk, &srv_pub).unwrap();
    assert_eq!(Some(dh), account::x25519(&srv_sk, &f.env_pub), "서버 쪽 계산도 같다");
    let mut msg = b"conoti-env-pop/1".to_vec();
    msg.extend_from_slice(&challenge);
    msg.extend_from_slice(&f.env_pub);
    msg.extend_from_slice(ACCT.as_bytes());
    let pop = account::pop(&f.env_sk, &f.env_pub, &srv_pub, &challenge, ACCT).unwrap();
    json!({
        "env_sk_hex": hex(&f.env_sk), "env_pub_b64url": b64url(&f.env_pub),
        "srv_eph_sk_hex": hex(&srv_sk), "srv_eph_pub_b64url": b64url(&srv_pub),
        "challenge_b64url": b64url(&challenge), "acct": ACCT,
        "x25519_hex": hex(&dh), "hmac_input_hex": hex(&msg), "pop_b64url": b64url(&pop)
    })
}

/// 이름 표준화(R14) — 손으로 적은 기대값
const NAME_CASES: &[(&str, &str, &str)] = &[
    ("controls_and_spaces", "  iPhone\u{0}\n 15 ", "iPhone 15"),
    ("rtl_override", "\u{202E}evil\u{202C}", "evil"),
    ("zero_width", "a\u{200B}b", "ab"),
    ("only_invisible_fillers", "\u{3164}\u{FFA0}\u{115F}\u{2800}\u{034F}\u{17B4}", "이름 없는 기기"),
    ("only_combining_marks", "\u{0301}\u{0301}", "이름 없는 기기"),
    ("fullwidth_nfkc", "ＡＢＣ\u{3000}ｘ", "ABC x"),
    ("variation_selectors", "a\u{FE0F}b\u{E0100}c", "abc"),
    ("plain_korean", "민지의 iPhone", "민지의 iPhone"),
    ("blank", "   ", "이름 없는 기기"),
];

pub(super) fn build() -> Value {
    let f = fix();
    let secret = seed("room-secret");
    let pkce_verifier = b64url(&seed("pkce-verifier"));
    let codes: Vec<Value> = [("abcd efgh jkmn", "ABCDEFGHJKMN"), ("ILO0-0000-0000", "110000000000"), ("abcd-efgh-jkmn", "ABCDEFGHJKMN")]
        .iter()
        .map(|(input, norm)| json!({"input": input, "normalized": norm, "s_hex": hex(&approve::code_psk(input).unwrap())}))
        .collect();
    let emoji = "😀".repeat(41);
    let mut names: Vec<Value> = NAME_CASES.iter().map(|(n, i, o)| json!({"name": n, "input": i, "output": o})).collect();
    names.push(json!({"name": "cut_at_40_codepoints", "input": emoji, "output": "😀".repeat(40)}));
    json!({
        "_about": "AI Inbox ↔ 코노티 계정 연결 기준값(v1). 형식·뜻은 docs/REMOTE.md. 모든 키·시드는 시험 전용(SHA-256(\"ai-inbox remote-vectors v1 — 시험 전용 / <이름>\")) — 실제 서버 키·계정이 아니다. 이 파일은 src-tauri/src/relay/remote_vectors.rs 가 글자 그대로 다시 만들어 대조한다.",
        "version": 1,
        "permit": {
            "format": "cp1.<b64url(payload)>.<b64url(Ed25519(sk[kid], \"conoti-remote-permit/1\" || 0x00 || payload))>",
            "sign_context": "conoti-remote-permit/1",
            "limits": {
                "payload_bytes": super::permit::MAX_PAYLOAD,
                "permit_chars": super::permit::MAX_PERMIT,
                "permit_chars_is": "3(cp1) + 1 + b64url(payload_bytes) + 1 + b64url(64) — payload_bytes 에서 도출(따로 정하지 않는다)",
                "payload_serialization": "UTF-8 원문 · 공백 없음 · \\u 이스케이프 금지",
                "lifetime_s": 60, "skew_with_offset_s": 30, "skew_without_offset_s": 120, "jti_memory": 4096
            },
            "keys": {
                "test_1": {"kid": f.k1.kid, "role": "현재 키 자리에 고정(시험)", "seed_hex": hex(&seed("permit-test-key-1")), "public_b64url": b64url(&f.k1.public())},
                "test_2": {"kid": f.k2.kid, "role": "다음(회전용) 키 자리에 고정(시험)", "seed_hex": hex(&seed("permit-test-key-2")), "public_b64url": b64url(&f.k2.public())},
                "test_attacker": {"kid": f.evil.kid, "role": "같은 kid 를 단 다른 키 — 고정하지 않는다", "seed_hex": hex(&seed("permit-test-key-attacker")), "public_b64url": b64url(&f.evil.public()), "pinned": false}
            },
            "pc": {"env_id": ENV_ID, "env_pub_b64url": b64url(&f.env_pub), "epk_b64url": b64url(&epk_of(&f.env_pub)), "acct": ACCT},
            "client": {"cid": CID, "cpk_b64url": b64url(&f.cpk)},
            "check_defaults": {"pinned": ["test_1", "test_2"], "remote_static": "client.cpk_b64url", "device_cid": "connect 일 때 client.cid, 그 밖에는 null", "device_permit_acct": null},
            "cases": permit_cases(&f)
        },
        "pop": pop_vector(&f),
        "pkce": {"verifier": pkce_verifier, "challenge_s256": account::pkce_challenge(&pkce_verifier)},
        "offer_code": {"salt": "conoti-ai-offer/1", "rounds": 100000, "cases": codes},
        "names": {"unnamed": names::UNNAMED, "max_codepoints": names::MAX_CHARS, "cases": names},
        "relay_frames": {
            "host_v1": transport::frame_host(&b64url(&secret), "0.12.0"),
            "host_env": transport::frame_host_env(&b64url(&secret), "0.12.0", "eyJ0ZXN0IjoxfQ.test.token", true),
            "ready_env": format!("{{\"t\":\"ready\",\"room\":\"{}\",\"env\":\"{ENV_ID}\",\"now\":{IAT},\"ping\":120,\"p2p\":1,\"plan\":{{\"notice_id\":\"n-01\",\"kind\":\"grace\",\"grace_until\":\"2027-01-15T00:00:00Z\"}}}}", super::room_of(&secret)),
            "note_kinds": ["client_revoked", "cap_changed", "env_removed", "env_suspended", "env_reactivated", "p2p_off"]
        }
    })
}

fn purpose_of(s: &str) -> Purpose {
    match s {
        "link" => Purpose::Link,
        "claim" => Purpose::Claim,
        _ => Purpose::Connect,
    }
}

fn run_case(f: &Fix, v: &Verifier, c: &Value, expect: &Value) {
    let ch = &c["check"];
    let remote = ch["remote_static"].as_str().map(|s| super::permit::b64url_strict(s).unwrap().try_into().unwrap()).unwrap_or(f.cpk);
    let got = v.verify(
        c["permit"].as_str().unwrap(),
        &Check { purpose: purpose_of(ch["purpose"].as_str().unwrap()), remote_static: &remote, device_cid: ch["device_cid"].as_str(), device_permit_acct: ch["device_permit_acct"].as_str() },
    );
    let name = c["name"].as_str().unwrap();
    match got {
        Ok(m) => {
            assert_eq!(expect["ok"], true, "{name}: 통과하면 안 되는데 통과");
            assert_eq!((m.cid.as_str(), m.acct.as_str(), m.cap.name(), m.p2p), (expect["cid"].as_str().unwrap(), expect["acct"].as_str().unwrap(), expect["cap"].as_str().unwrap(), expect["p2p"].as_bool().unwrap()), "{name}");
            assert_eq!(m.ck.map(|k| k.name()), expect["ck"].as_str(), "{name}");
            assert_eq!(m.cc.as_deref(), expect["cc"].as_str(), "{name}");
            assert_eq!(m.nm.as_deref(), expect["nm"].as_str(), "{name}");
        }
        Err(r) => {
            assert_eq!(expect["ok"], false, "{name}: {r:?} 로 거절됨");
            assert_eq!(Some(r.code()), expect["reject"].as_str(), "{name}");
        }
    }
}

#[test]
fn remote_vectors_file_is_rebuilt_byte_for_byte() {
    let built = serde_json::to_string_pretty(&build()).unwrap() + "\n";
    assert!(built == FILE, "docs/remote-vectors.json 이 코드와 다르다 — 의도한 변경이면 AI_INBOX_WRITE_VECTORS=1 로 다시 쓰고 diff 를 본다");
}

#[test]
fn remote_vectors_permit_cases_hold() {
    let f = fix();
    let file: Value = serde_json::from_str(FILE).unwrap();
    let cases = file["permit"]["cases"].as_array().unwrap();
    assert!(cases.len() >= 45, "사례 수 {}", cases.len());
    let codes: std::collections::BTreeSet<&str> = cases.iter().filter_map(|c| c["expect"]["reject"].as_str()).collect();
    let all = ["format", "version", "kid", "sig", "lifetime", "expired", "env", "env_key", "account", "client_key", "purpose", "client"];
    for code in all {
        assert!(codes.contains(code), "실패 사유 {code} 사례가 없다");
    }
    let ctx = PermitCtx { env_id: ENV_ID.into(), env_pub: f.env_pub, acct: ACCT.into() };
    for c in cases {
        let ch = &c["check"];
        let now = ch["now"].as_i64().unwrap();
        let v = Verifier::new(KeyRing::new(vec![(f.k1.kid.clone(), f.k1.public()), (f.k2.kid.clone(), f.k2.public())]), ctx.clone()).with_clock(move || now);
        use super::approve::PermitCheck;
        v.observe_server_time(ch["offset"].as_i64());
        run_case(&f, &v, c, &c["expect"]);
        if let Some(t) = c.get("then") {
            run_case(&f, &v, c, &t["expect"]);
        }
        // 서명된 사례는 서명 입력·서명이 바이트 그대로(Ed25519 는 결정적)
        if let Some(si) = c["signing_input_hex"].as_str() {
            let permit = c["permit"].as_str().unwrap();
            let payload = super::permit::b64url_strict(permit.split('.').nth(1).unwrap()).unwrap();
            assert_eq!(hex(&signing_input(&payload)), si);
            if let Some(p) = c["payload"].as_str() {
                assert_eq!(p.as_bytes(), &payload[..]);
            }
        }
    }
    // 거절 사유 13종(설계 §10-4 D-9) — replay 는 then 으로
    assert!(cases.iter().any(|c| c["then"]["expect"]["reject"] == "replay"));
    assert_eq!(all.len() + 1, 13);
    // Reject 의 코드 이름이 벡터와 같은 철자
    for r in [Reject::Format, Reject::Version, Reject::Kid, Reject::Sig, Reject::Lifetime, Reject::Expired, Reject::Env, Reject::EnvKey, Reject::Account, Reject::ClientKey, Reject::Purpose, Reject::Client, Reject::Replay] {
        assert!(all.contains(&r.code()) || r == Reject::Replay);
    }
}

#[test]
fn remote_vectors_pop_pkce_codes_names() {
    let file: Value = serde_json::from_str(FILE).unwrap();
    let p = &file["pop"];
    let h = |k: &str| -> [u8; 32] { super::unhex(p[k].as_str().unwrap()).unwrap().try_into().unwrap() };
    let b = |k: &str| -> [u8; 32] { super::permit::b64url_strict(p[k].as_str().unwrap()).unwrap().try_into().unwrap() };
    let (env_sk, srv_sk) = (h("env_sk_hex"), h("srv_eph_sk_hex"));
    let (env_pub, srv_pub, challenge) = (b("env_pub_b64url"), b("srv_eph_pub_b64url"), b("challenge_b64url"));
    assert_eq!(crypto::public_of(&env_sk).unwrap(), env_pub);
    assert_eq!(crypto::public_of(&srv_sk).unwrap(), srv_pub);
    let acct = p["acct"].as_str().unwrap();
    assert_eq!(b64url(&account::pop(&env_sk, &env_pub, &srv_pub, &challenge, acct).unwrap()), p["pop_b64url"].as_str().unwrap());
    // 저차 점(0)으로는 증명을 만들지 않는다
    assert!(account::pop(&env_sk, &env_pub, &[0u8; 32], &challenge, acct).is_none());
    let k = &file["pkce"];
    assert_eq!(account::pkce_challenge(k["verifier"].as_str().unwrap()), k["challenge_s256"].as_str().unwrap());
    for c in file["offer_code"]["cases"].as_array().unwrap() {
        let input = c["input"].as_str().unwrap();
        assert_eq!(approve::normalize_code(input).as_deref(), c["normalized"].as_str());
        assert_eq!(hex(&approve::code_psk(input).unwrap()), c["s_hex"].as_str().unwrap());
    }
    for c in file["names"]["cases"].as_array().unwrap() {
        assert_eq!(names::standardize(c["input"].as_str().unwrap()), c["output"].as_str().unwrap(), "{}", c["name"]);
    }
    // 중계 프레임: v1 host 는 0.10.1 과 같은 모양, env host 는 그 뒤에 env_auth·links 만
    let fr = &file["relay_frames"];
    let v1 = fr["host_v1"].as_str().unwrap();
    let env = fr["host_env"].as_str().unwrap();
    assert!(v1.starts_with(r#"{"t":"host","v":1,"secret":""#) && v1.ends_with(r#","app":"0.12.0"}"#));
    assert_eq!(env, format!("{},\"env_auth\":\"eyJ0ZXN0IjoxfQ.test.token\",\"links\":1}}", &v1[..v1.len() - 1]));
    let ready: Value = serde_json::from_str(fr["ready_env"].as_str().unwrap()).unwrap();
    let info = transport::ServerInfo::from_ready(&ready, IAT - 5);
    assert_eq!((info.env_bound, info.p2p_ok, info.offset_s), (true, true, Some(5)));
}

/// 벡터의 시험 키(시드 공개)가 운영·개발 고정 키 자리(바이너리 상수·빌드 환경 변수)에 들어가면 실패한다.
/// 상수 자리는 빌드도 실패한다(`permit::VECTOR_TEST_KEYS` 의 const 단언) — 여기서는 그 상수가 실제 시드의 공개키와 같은지와
/// 단언 함수가 정말로 시험 키를 잡는지(되돌리면 실패)까지 본다
#[test]
fn pinned_slots_never_hold_vector_test_keys() {
    let f = fix();
    let test_keys = [f.k1.public(), f.k2.public(), f.evil.public()];
    assert_eq!(super::permit::VECTOR_TEST_KEYS.to_vec(), test_keys.iter().map(|k| b64url(k)).collect::<Vec<_>>(), "상수 = 벡터 시드의 공개키");
    let file: Value = serde_json::from_str(FILE).unwrap();
    for (name, k) in file["permit"]["keys"].as_object().unwrap() {
        assert!(name.starts_with("test_") && k["kid"].as_str().unwrap().starts_with("test-"), "시험 키는 이름부터 시험: {name}");
        assert!(super::permit::VECTOR_TEST_KEYS.contains(&k["public_b64url"].as_str().unwrap()), "{name}");
    }
    for server in ["prod", "dev"] {
        for (kid, key) in KeyRing::for_server(server).entries() {
            assert!(!test_keys.contains(key), "{server} 고정 키 자리에 시험 키({kid})");
            assert!(!kid.starts_with("test"), "{server} 고정 키 이름이 시험 이름({kid})");
        }
    }
    // 단언 함수가 정말로 잡는다(이 함수가 늘 참을 돌려주는 변이를 막는다)
    assert!(super::permit::slots_clean(&[None, None]));
    assert!(!super::permit::slots_clean(&[Some(("prod-1", super::permit::VECTOR_TEST_KEYS[0])), None]), "시험 공개키");
    assert!(!super::permit::slots_clean(&[None, Some(("test-2", "AAAA"))]), "시험 이름");
    assert!(super::permit::env_clean(None) && super::permit::env_clean(Some("p1:AAAA")));
    assert!(!super::permit::env_clean(Some(&format!("p1:AAAA,p2:{}", super::permit::VECTOR_TEST_KEYS[2]))), "빌드 환경 변수의 시험 키");
}

#[test]
#[ignore]
fn write_remote_vectors() {
    if std::env::var("AI_INBOX_WRITE_VECTORS").as_deref() != Ok("1") {
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/remote-vectors.json");
    std::fs::write(path, serde_json::to_string_pretty(&build()).unwrap() + "\n").unwrap();
}
