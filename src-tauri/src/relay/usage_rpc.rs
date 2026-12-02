//! 폰의 구독 사용량 보기 — `usage_get`(0.13.0, caps `usage1`, 규격 docs/RELAY.md §4-8). 값을 읽는 쪽은 `crate::usage`.
//!
//! - **`hello.p.caps` 에 `usage1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 **설정 "사용량 표시" ∧ "폰에도 보이기"가 켜져 있을 때만** `usage1` 을 되돌려 싣는다. 기기 권한(답·관리·예약)은 보지 않는다 —
//!   세션 목록처럼 연결된 기기면 보기만.
//! - 읽기 전용 · 재전송 기억(xid)에 넣지 않는다 · 바뀜 알림 없음(폰이 화면을 열 때 부른다).
//! - 응답은 숫자·시각·플랜 이름뿐이다(경로·세션·글 없음). 꺼져 있으면 `rejected` + 최상위 `reason_code: "usage_off"`.

use rusqlite::Connection;
use serde_json::Value;

use super::rpc::SchedRej;
use crate::usage;

pub const METHOD: &str = "usage_get";
/// 요청 본문(`p`) 상한 — 칸이 없다(`{}`)
pub const P_MAX: usize = 1024;
const OFF: &str = "PC 에서 사용량 보이기를 꺼 둠";

/// 요청 하나 — 성공이면 `usage::View`(RELAY §4-8 의 모양)
pub fn call(conn: &Connection, p: &Value, roots: &usage::Roots, now_ms: i64) -> Result<Value, SchedRej> {
    let small = serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX);
    if !(p.is_null() || p.is_object()) || !small {
        return Err(SchedRej("bad_request", "p".into(), None));
    }
    if !usage::phone(conn) {
        return Err(SchedRej("rejected", OFF.into(), Some("usage_off")));
    }
    serde_json::to_value(usage::view_of(roots, now_ms)).map_err(|_| SchedRej("internal", "사용량을 읽지 못했습니다".into(), None))
}
