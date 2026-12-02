//! 계정 연결·허가증·요금제 알림·원격 기기 알림의 **사용자에게 보이는 문구**(한국어, 앱과 같은 합니다체) — 새 문구는 여기에만 둔다.
//! 화면(React)은 이 문구를 받아 그대로 그린다(단추 이름까지). 서버가 준 글(이름 등)은 표준화한 뒤에만 끼운다.
//! 허가증 거절 사유(`permit_reject`)는 폰에 가는 rpc 글이라 말투를 바꾸지 않는다(폰 앱이 그대로 보인다).

use super::permit::Reject;

/// 허가증 거절 사유(rpc `permit` 의 `msg` 뒤쪽 — 앞머리는 코드)
pub fn permit_reject(r: Reject) -> &'static str {
    match r {
        Reject::Format => "허가증 형식이 올바르지 않아요",
        Reject::Version => "이 PC 가 모르는 허가증 판이에요 — Conoti AI 를 업데이트하세요",
        Reject::Kid => "이 PC 가 모르는 서버 키로 서명된 허가증이에요",
        Reject::Sig => "허가증 서명이 맞지 않아요",
        Reject::Lifetime => "허가증 유효 기간이 올바르지 않아요",
        Reject::Expired => "허가증 시간이 맞지 않아요(만료됐거나 기기·PC 시계가 틀림)",
        Reject::Env => "다른 컴퓨터용 허가증이에요",
        Reject::EnvKey => "이 컴퓨터의 열쇠와 맞지 않는 허가증이에요",
        Reject::Account => "이 PC 의 코노티 계정이 아닌 허가증이에요",
        Reject::ClientKey => "이 기기의 열쇠와 맞지 않는 허가증이에요",
        Reject::Purpose => "이 자리에 쓸 수 없는 허가증이에요",
        Reject::Client => "이 기기에 맞지 않는 허가증이에요",
        Reject::Replay => "이미 쓴 허가증이에요 — 새로 받아 주세요",
    }
}

/// 계정 연결 상태 한 줄(설정 → 폰 연결 → 코노티 계정)
pub fn state_line(phase: &str) -> &'static str {
    match phase {
        "none" => "코노티 계정에 연결돼 있지 않습니다 — 폰 연결(QR)은 그대로 쓸 수 있습니다",
        "linked" => "코노티 계정에 연결됨 — 서버 확인을 기다리는 중",
        "bound" => "코노티 계정에 연결됨",
        "grace" => "요금제가 바뀌어 남길 컴퓨터를 고르는 중입니다",
        "suspended" => "정지됨(요금제 한도) — 폰 연결(QR)은 계속 쓸 수 있습니다",
        "busy" => "지금 서버가 붐벼 계정 연결을 잠시 쓰지 못합니다 — 폰 연결(QR)은 그대로입니다",
        "auth" => "서버가 이 컴퓨터의 계정 확인을 받지 않았습니다 — 잠시 뒤 다시 시도합니다",
        "taken" => "다른 곳에서 같은 컴퓨터가 연결해 넘어갔습니다(복제본일 수 있습니다)",
        "removed" => "이 컴퓨터가 계정에서 빠졌습니다 — 계정 기기는 멈춰 두었습니다. 다시 쓰려면 계정을 다시 연결하세요",
        "reused" => "이 컴퓨터의 계정 열쇠가 다른 곳에서 쓰였습니다 — 안전을 위해 끊었습니다. 계정을 다시 연결하세요",
        "invalid" => "이 컴퓨터의 계정 연결이 더는 유효하지 않습니다 — 계정을 다시 연결하세요",
        "inactive" => "코노티 계정이 탈퇴·정지 상태라 연결할 수 없습니다",
        "broken" => "계정 연결 정보 파일이 손상됐습니다 — 계정을 다시 연결하세요",
        "other_server" => "다른 코노티 서버에 연결된 계정입니다 — 이 PC 에서는 쓰지 않습니다",
        "offline" => "코노티 서버에 닿지 못했습니다 — 잠시 뒤 다시 시도합니다",
        "unreadable" => "계정 연결 정보 파일을 읽지 못했습니다(권한·디스크) — 손상으로 보지 않고 잠시 뒤 다시 읽습니다",
        _ => "계정 연결 상태를 확인하지 못했습니다",
    }
}

/// 계정 연결(환경 등록) 실패 — 서버 오류 코드별(대문자 상수·소문자 둘 다 받는다). `code` 는 영숫자·밑줄만 남긴 값이다(`HttpApi::call`)
pub fn enroll_error(code: &str, limit: Option<i64>, active: Option<i64>) -> String {
    match code.to_ascii_uppercase().as_str() {
        "ENV_LIMIT" => match (limit, active) {
            (Some(1), _) => "무료 요금제에서는 컴퓨터를 1대 연결할 수 있습니다 — 계정 한도로 등록하지 못했습니다. 폰 연결(QR)은 계속 쓸 수 있습니다".into(),
            (Some(l), Some(a)) => format!("컴퓨터를 {l}대까지 연결할 수 있습니다({a}/{l}) — 계정 한도로 등록하지 못했습니다. 폰 연결(QR)은 계속 쓸 수 있습니다"),
            _ => "계정 한도로 등록하지 못했습니다 — 폰 연결(QR)은 계속 쓸 수 있습니다".into(),
        },
        "ENROLL_PAUSED" => "잠시 새 컴퓨터를 연결할 수 없습니다 — 이미 연결된 컴퓨터는 그대로 씁니다".into(),
        "ENV_TAKEN" => "이 컴퓨터는 이미 다른 코노티 계정에 연결돼 있습니다".into(),
        "POP_INVALID" => "이 컴퓨터의 열쇠를 확인하지 못했습니다 — 다시 시도하세요".into(),
        "CODE_INVALID" => "연결 코드가 틀렸거나 만료됐습니다 — 처음부터 다시 시도하세요".into(),
        "ENV_REPLACE_LIMIT" => "이어받기 한도에 걸렸습니다(하루 1번 · 30일 안 5번)".into(),
        "MFA_REQUIRED" | "STEPUP_REQUIRED" => "코노티 계정에 보안 키(패스키)를 먼저 등록해야 합니다".into(),
        // 403 — 동작 확인(step-up)에서 패스키·복구 코드 확인이 실패했다(서버: 10분에 10번 실패하면 10분 막음)
        "STEPUP_FAILED" => "보안 키(패스키) 확인에 실패했습니다 — 브라우저에서 다시 확인하세요. 여러 번 실패하면 잠시 막힙니다".into(),
        // 503 — 서버가 지금 허가증을 발급하지 못한다(서명 키 준비 전 등 — 기능 단위로 닫힘)
        "PERMIT_UNAVAILABLE" => "지금 코노티 서버가 허가증을 발급하지 못합니다 — 잠시 뒤 다시 시도하세요. 폰 연결(QR)은 그대로 쓸 수 있습니다".into(),
        "MFA_RESET_PENDING" => "2단계 인증 초기화가 진행 중이라 지금은 연결할 수 없습니다".into(),
        "LOGIN_PROOF_REQUIRED" => "브라우저에서 코노티에 다시 로그인한 뒤 연결하세요".into(),
        "ACCOUNT_INACTIVE" => state_line("inactive").into(),
        "NET" => "코노티 서버에 닿지 못했습니다 — 인터넷 연결을 확인하세요".into(),
        "STATE" => "브라우저에서 돌아온 값이 이 요청과 맞지 않습니다 — 처음부터 다시 시도하세요".into(),
        "TIMEOUT" => "5분 안에 브라우저에서 연결을 마치지 못했습니다".into(),
        "CANCELLED" => "계정 연결을 취소했습니다".into(),
        "BAD_RESPONSE" => "코노티 서버의 응답이 올바르지 않습니다".into(),
        "SAVE" => "계정 연결 정보를 저장하지 못했습니다(디스크를 확인하세요)".into(),
        "ALREADY_LINKED" => ALREADY_LINKED.into(),
        "LOCKED" => "다른 Conoti AI 가 계정 연결 정보를 쓰는 중입니다 — 잠시 뒤 다시 시도하세요".into(),
        "LOCK_FAIL" => "계정 연결 정보의 잠금 파일을 쓰지 못했습니다 — 데이터 폴더의 권한과 디스크를 확인하세요".into(),
        "FILE_READ" => "계정 연결 정보 파일을 읽지 못했습니다(권한·디스크) — 잠시 뒤 다시 시도하세요".into(),
        _ => format!("계정 연결에 실패했습니다({code})"),
    }
}

pub const LINKED_OK: &str = "이 컴퓨터를 코노티 계정에 연결했습니다";
pub const UNLINKED_OK: &str = "코노티 계정 연결을 끊었습니다 — 계정 기기는 이 PC 에 접속할 수 없습니다. 폰 연결(QR)은 그대로입니다";
pub const UNLINKED_SERVER_FAIL: &str = "이 PC 에서는 연결을 끊었지만 서버에 알리지 못했습니다 — 앱이나 웹의 컴퓨터 목록에서 지워 주세요";
pub const ENROLL_CONFIRM_DENIED: &str = "계정 등록 요청을 거절했습니다";
/// 이미 계정에 연결된 PC 에 새 등록(폰 경유 rpc `env_enroll` 의 오류 `already_linked` · 브라우저 길 · 등록 확인)이 왔을 때.
/// 계정을 바꾸는 길은 PC 화면의 [연결 끊기] 하나뿐이다(폰에도 이 글이 가므로 PC 화면의 위치를 적는다)
pub const ALREADY_LINKED: &str = "이 컴퓨터는 이미 코노티 계정에 연결돼 있습니다 — 다른 계정으로 바꾸려면 PC 의 설정 → 폰 연결 → 코노티 계정에서 먼저 [연결 끊기]를 하세요";
/// 폰 경유 등록 확인 창에서 [등록]을 눌렀는데 기다리는 요청이 없거나 2분이 지났을 때
pub const ENROLL_NO_PENDING: &str = "기다리는 계정 등록 요청이 없거나 시간이 지났습니다";
/// 계정 연결 기능이 준비되지 않았을 때(화면 명령)
pub const ACCOUNT_UNAVAILABLE: &str = "계정 연결을 쓸 수 없습니다";
/// 이 빌드가 지금 서버에 새 계정 연결을 할 수 없을 때(`account::account_connect_available` 거짓 — 운영 서버 준비 전) 연결 시작·등록 명령이
/// 돌려주는 안내(실패가 아니어서 지난 오류로 남기지 않는다). 화면의 막힌 연결 단추 옆 안내(`src/remoteText.ts` `ACCOUNT.soon`)와 글자까지
/// 같다(`tests/accountLink.test.ts` 가 대조)
pub const LINK_SOON: &str = "계정으로 연결은 곧 지원됩니다. 지금은 QR 로 폰과 연결할 수 있습니다.";

/// 화면에 띄울 알림 한 건 — 제목·본문·단추(id, 이름)
#[derive(Clone, Debug, serde::Serialize, PartialEq)]
pub struct NoticeText {
    pub title: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
}

fn n(title: &str, body: String, actions: &[(&str, &str)]) -> NoticeText {
    NoticeText { title: title.into(), body, actions: actions.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }
}

/// 폰이 보낸 계정 등록 요청(rpc `env_enroll`)의 PC 확인 창 — `by` = 보낸 기기 이름(표준화된 값)
pub fn enroll_confirm(by: &str) -> NoticeText {
    n(
        "이 PC 를 코노티 계정에 등록할까요?",
        format!("'{by}' 이(가) 보낸 요청입니다. 등록하면 그 계정의 폰·브라우저가 이 PC 를 목록에서 보고 연결을 청할 수 있습니다(들이기·권한은 여전히 이 PC 에서 정합니다). 내가 보낸 것이 아니면 거절하세요."),
        &[("enroll_yes", "등록"), ("enroll_no", "거절")],
    )
}

/// 알림에 끼우는 현지 시각의 모양(chrono 형식) — "1월 15일 09:00"
pub const NOTICE_TIME_FMT: &str = "%-m월 %-d일 %H:%M";

/// 요금제 알림(앱 안 팝업 — 서버 `ready.plan`). `until` = 유예 끝 시각(이미 이 PC 의 현지 시각 글)
pub fn plan_notice(kind: &str, until: Option<&str>) -> Option<NoticeText> {
    Some(match kind {
        "grace" => n(
            "Pro 가 끝났습니다",
            match until {
                Some(t) => format!("{t}까지 남길 컴퓨터를 골라 주세요. 고르지 않으면 최근에 쓴 컴퓨터를 남깁니다. 남기지 않은 컴퓨터는 정지되지만 폰 연결(QR)은 계속 됩니다."),
                None => "곧 남길 컴퓨터를 골라 주세요. 고르지 않으면 최근에 쓴 컴퓨터를 남깁니다. 남기지 않은 컴퓨터는 정지되지만 폰 연결(QR)은 계속 됩니다.".into(),
            },
            &[("keep", "이 컴퓨터를 남기기"), ("choose", "다른 컴퓨터 고르기"), ("later", "나중에")],
        ),
        "grace_ended" => n(
            "남길 컴퓨터가 정해졌습니다",
            "요금제 한도에 맞춰 일부 컴퓨터가 정지됐습니다. 이 컴퓨터의 상태는 설정 → 폰 연결 → 코노티 계정에서 볼 수 있습니다.".into(),
            &[("keep", "이 컴퓨터를 남기기"), ("choose", "남길 컴퓨터 바꾸기"), ("later", "닫기")],
        ),
        "reactivated" => n("컴퓨터가 다시 켜졌습니다", "정지됐던 컴퓨터가 다시 연결됐습니다.".into(), &[("later", "닫기")]),
        _ => return None,
    })
}

/// [이 컴퓨터를 남기기] 결과
pub fn keep_result(code: Option<&str>, retry_after_s: Option<u64>) -> String {
    match code.map(str::to_ascii_uppercase).as_deref() {
        None => "이 컴퓨터를 남길 컴퓨터로 정했습니다".into(),
        Some("ENV_KEEP_CHOOSE") => "남길 컴퓨터는 앱이나 웹에서 골라 주세요".into(),
        Some("ENV_SWITCH_COOLDOWN") => match retry_after_s {
            Some(s) => format!("남길 컴퓨터는 하루에 한 번 바꿀 수 있습니다 — 약 {}시간 뒤에 다시", s.div_ceil(3600).max(1)),
            None => "남길 컴퓨터는 하루에 한 번 바꿀 수 있습니다".into(),
        },
        Some("NET") => "코노티 서버에 닿지 못했습니다 — 잠시 뒤 다시 시도하세요".into(),
        Some(c) => format!("남길 컴퓨터로 정하지 못했습니다({c})"),
    }
}

/// 보안·계정 알림(OS 알림 + 앱 안) — 서버 신호·로컬 감지
pub fn security(kind: &str) -> Option<NoticeText> {
    Some(match kind {
        "env_removed" => n("이 컴퓨터가 계정에서 빠졌습니다", state_line("removed").into(), &[("later", "닫기")]),
        "env_suspended" => n(
            "이 컴퓨터가 정지됐습니다(요금제 한도)",
            "계정 기기는 곧 접속이 끊깁니다. 폰 연결(QR)은 계속 쓸 수 있습니다.".into(),
            &[("keep", "이 컴퓨터를 남기기"), ("choose", "다른 컴퓨터 고르기"), ("later", "닫기")],
        ),
        "env_reactivated" => n("이 컴퓨터가 다시 켜졌습니다", "계정 기기가 다시 접속할 수 있습니다.".into(), &[("later", "닫기")]),
        "cred_reused" => n("계정 열쇠가 다른 곳에서 쓰였습니다", state_line("reused").into(), &[("later", "닫기")]),
        "taken" => n(
            "다른 곳에서 같은 컴퓨터가 연결했습니다",
            "복제한 컴퓨터일 수 있습니다. 내가 한 것이 아니면 코노티 앱이나 웹에서 이 컴퓨터를 지우고 다시 연결하세요.".into(),
            &[("later", "닫기")],
        ),
        "clock" => n(
            "이 PC 시계가 틀렸습니다",
            "서버 시각과 한 시간 넘게 다릅니다. 계정 기기 접속은 서버 시각으로 맞춰 계속 되지만, 시계를 맞춰 두세요.".into(),
            &[("later", "닫기")],
        ),
        "inactive" => n("코노티 계정을 쓸 수 없습니다", state_line("inactive").into(), &[("later", "닫기")]),
        _ => return None,
    })
}

/// 원격 기기 관리 동작 이름(이벤트 `relay-remote-admin` 의 `op` — Rust 가 정한 값만 온다)
pub fn admin_op(op: &str) -> &'static str {
    match op {
        "offer_bind" => "새 기기 들이기",
        "unpair" => "스스로 연결 해제",
        "revoke" => "다른 기기 해제",
        "lower" => "다른 기기 권한 낮추기",
        _ => "기기 관리",
    }
}

/// 권한·승인 모듈의 화면 이벤트에 맞춘 OS 알림(제목, 본문). `name`·`by` 는 표준화된 기기 이름, `op` 는 `admin_op` 의 값
pub fn device_event(event: &str, name: &str, by: &str, op: &str) -> Option<(String, String)> {
    Some(match event {
        "relay-claim" => ("계정 기기로 바꾸기 요청".into(), format!("{name} — Conoti AI 에서 허용하거나 거절하세요")),
        "relay-device-added" => ("원격으로 새 기기가 들어왔습니다".into(), format!("{name} (보기만) — {by} 이(가) 들였습니다")),
        "relay-device-hold" => ("서버에서 기기 연결이 해제됐습니다".into(), format!("{name} — 멈춰 두었습니다. PC 에서 해제하거나 보류를 풀 수 있습니다")),
        "relay-remote-admin" => ("원격 기기 관리".into(), format!("{by} 이(가) 기기를 바꿨습니다({})", admin_op(op))),
        "relay-enroll" => ("이 PC 를 계정에 등록하는 요청".into(), format!("{by} 이(가) 보냈습니다 — Conoti AI 에서 확인하세요")),
        // 폰이 허용 확인·질문에 답했다(RELAY §4-11) — 결정 이름만(명령·질문·답 글 없음)
        "prompt-phone-decided" => ("허용 확인을 폰에서 답했습니다".into(), format!("{name} — {op}")),
        // 폰이 세션 명령을 시작했다(RELAY §4-12) — 명령 이름만(세션 이름·내용 없음)
        "cmd-phone-run" => ("폰에서 세션 명령을 시작했습니다".into(), format!("{name} — {op}")),
        // 폰이 세션 설정(모드·모델·effort 덮어쓰기)을 바꿨다(RELAY §4-13) — 칸 이름만(세션 이름·값 없음)
        "ctl-phone-set" => ("폰에서 세션 설정을 바꿨습니다".into(), format!("{name} — {op}")),
        _ => return None,
    })
}

/// 계정 연결 브라우저 창에 돌아온 뒤 보일 짧은 HTML(루프백 응답)
pub const LOOPBACK_DONE_HTML: &str = "<!doctype html><meta charset=utf-8><title>Conoti AI</title><p style=\"font:16px system-ui;margin:3em\">Conoti AI 로 돌아가세요 — 이 창은 닫아도 됩니다.</p>";
pub const LOOPBACK_BAD_HTML: &str = "<!doctype html><meta charset=utf-8><title>Conoti AI</title><p style=\"font:16px system-ui;margin:3em\">이 요청은 Conoti AI 가 기다리던 것이 아닙니다.</p>";

#[cfg(test)]
mod tests {
    #[test]
    fn server_codes_added_in_r4_3_have_their_own_text() {
        use super::enroll_error;
        let generic = |c: &str| format!("계정 연결에 실패했습니다({c})");
        for code in ["STEPUP_FAILED", "PERMIT_UNAVAILABLE"] {
            let t = enroll_error(code, None, None);
            assert_ne!(t, generic(code), "{code} 는 일반 오류가 아니다");
            assert!(t.contains("니다"), "합니다체: {t}");
            assert_eq!(enroll_error(&code.to_ascii_lowercase(), None, None), t, "소문자 코드도 같은 문구");
        }
        assert!(enroll_error("STEPUP_FAILED", None, None).contains("패스키"));
        assert!(enroll_error("PERMIT_UNAVAILABLE", None, None).contains("폰 연결(QR)은 그대로"));
        // 모르는 코드는 예전처럼 일반 오류
        assert_eq!(enroll_error("SOMETHING_NEW", None, None), generic("SOMETHING_NEW"));
    }

    use super::*;

    /// 계정 연결을 아직 못 하는 서버의 안내는 실패가 아니라 안내 — QR 연결은 된다고 알리고, 서버 이름·개발 얘기는 없다(합니다체)
    #[test]
    fn link_soon_is_a_notice_not_a_failure() {
        let t = LINK_SOON;
        assert!(!t.contains("실패") && t.contains("곧 지원됩니다") && t.contains("QR"), "{t}");
        assert!(!t.contains("개발") && !t.contains("conoti.app") && t.ends_with("니다."), "{t}");
    }

    /// 화면이 받는 모든 계정 단계(account.rs `StatusView::phase`)에 제 문구가 있다(기본 문구로 떨어지지 않는다)
    #[test]
    fn every_phase_has_its_line() {
        let fallback = state_line("?");
        for p in ["none", "linked", "bound", "grace", "suspended", "busy", "auth", "taken", "removed", "reused", "invalid", "inactive", "broken", "other_server", "offline", "unreadable"] {
            assert_ne!(state_line(p), fallback, "{p}");
        }
    }

    /// 원격 기기 알림은 정해진 이벤트·동작만 — 모르는 것은 알리지 않거나 일반 이름으로
    #[test]
    fn device_events_are_fixed() {
        assert!(device_event("relay-pair", "a", "b", "").is_none());
        let (t, b) = device_event("relay-remote-admin", "", "폰", "revoke").unwrap();
        assert_eq!(t, "원격 기기 관리");
        assert!(b.contains("다른 기기 해제"));
        assert_eq!(admin_op("<script>"), "기기 관리");
        assert!(device_event("relay-device-added", "새 브라우저", "폰", "").unwrap().1.contains("보기만"));
    }
}
