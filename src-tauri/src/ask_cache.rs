//! 열린 요청의 "사용자에게 묻고 끝났나" 판정(`text::asks_user`) 메모.
//!
//! 수집 스레드는 틱(1.5초)마다 열린 요청 전부의 상태를 다시 정한다(`Ingestor::recheck_open` → `status_of`). 상태 자체는 바깥 신호
//! (등록부·Stop 훅·프로세스 종료)로 바뀌므로 매번 다시 봐야 하지만, 그 안의 `asks_user` 는 **응답 글 하나만의 순수 함수**다(정적 정규식만 쓰고
//! 설정·전역 상태를 읽지 않는다). 응답이 그대로인데 틱마다 정규식을 다시 돌리던 것이 대기 CPU 의 대부분이었다.
//!
//! 규칙
//! - 열쇠: (세션 ID, 요청 ID). 값: 판정할 때의 응답 **길이 + 내용 해시** 와 판정 결과. 응답이 한 글자라도 바뀌면 길이나 해시가 달라져
//!   다시 판정한다 — 그래서 응답을 고치는 모든 길(새 줄 · 가림 · 다시 읽기)을 따로 무효화할 필요가 없다.
//! - 열쇠가 겹치거나(해시) 같은 요청 ID 가 다른 세션에 있어도 틀린 값을 주지 않는다: 값을 쓰기 전에 내용 길이·해시를 맞춰 보고, 다르면 다시 판정한다.
//!   틀릴 수 있는 경우는 같은 길이의 다른 글이 64비트 해시까지 같을 때뿐이다.
//! - 무효화: 판정 규칙은 컴파일된 코드라 규칙·`PARSER_VERSION` 이 바뀌면 프로세스가 새로 뜨고 메모도 빈 채로 시작한다. 설정은 판정의 재료가
//!   아니다(상태는 메모하지 않는다 — 판정 결과만). 기록을 처음부터 다시 읽거나 세션을 지워도 따로 비우지 않는다 — 내용이 같으면 같은 답이고,
//!   쓰이지 않는 항목은 상한에서 밀려난다.
//! - 메모리 상한: 항목 [`CAP`] 개(항목당 수십 바이트). 넘으면 가장 오래 안 쓴 것부터 4분의 1 을 한꺼번에 버린다(LRU 근사, 상각 O(1)).
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// 메모 항목 상한. 열린 요청(세션당 보통 하나 + 작업 중에 보낸 말)보다 넉넉하게 — 실제 기록 2천 세션 규모에서도 다 들어간다
pub const CAP: usize = 4096;

#[derive(Clone, Copy)]
struct Entry {
    len: usize,
    hash: u64,
    verdict: bool,
    used: u64,
}

pub struct AskCache {
    map: HashMap<u64, Entry>,
    clock: u64,
    cap: usize,
    /// (메모로 답한 수, 다시 판정한 수) — 시험이 메모가 실제로 쓰이는지 본다
    #[cfg(test)]
    counts: (u64, u64),
}

impl Default for AskCache {
    fn default() -> Self {
        AskCache::with_cap(CAP)
    }
}

fn key_of(sid: &str, turn: &str) -> u64 {
    let mut h = DefaultHasher::new();
    sid.hash(&mut h);
    turn.hash(&mut h);
    h.finish()
}

fn digest(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(s.as_bytes());
    h.finish()
}

impl AskCache {
    /// 상한을 정해 만든다. 0 이면 메모하지 않는다(매번 판정 — 시험의 "메모 끔" 쪽)
    pub fn with_cap(cap: usize) -> AskCache {
        AskCache {
            map: HashMap::new(),
            clock: 0,
            cap,
            #[cfg(test)]
            counts: (0, 0),
        }
    }

    /// `text::asks_user(response)` 와 같은 값. 같은 요청의 같은 응답이면 정규식을 다시 돌리지 않는다
    pub fn asks_user(&mut self, sid: &str, turn: &str, response: &str) -> bool {
        if self.cap == 0 {
            #[cfg(test)]
            {
                self.counts.1 += 1;
            }
            return crate::text::asks_user(response);
        }
        self.clock += 1;
        let key = key_of(sid, turn);
        let len = response.len();
        let hash = digest(response);
        if let Some(e) = self.map.get_mut(&key) {
            if e.len == len && e.hash == hash {
                e.used = self.clock;
                #[cfg(test)]
                {
                    self.counts.0 += 1;
                }
                return e.verdict;
            }
        }
        #[cfg(test)]
        {
            self.counts.1 += 1;
        }
        let verdict = crate::text::asks_user(response);
        self.map.insert(key, Entry { len, hash, verdict, used: self.clock });
        if self.map.len() > self.cap {
            self.evict();
        }
        verdict
    }

    /// 가장 오래 안 쓴 항목부터 상한의 4분의 1 을 버린다(넘칠 때마다 하나씩 버리면 매번 정렬이 든다)
    fn evict(&mut self) {
        let keep = self.cap - self.cap / 4;
        let mut ages: Vec<(u64, u64)> = self.map.iter().map(|(k, e)| (e.used, *k)).collect();
        ages.sort_unstable();
        let drop = self.map.len().saturating_sub(keep);
        for (_, k) in ages.into_iter().take(drop) {
            self.map.remove(&k);
        }
    }

    /// 지금 든 항목 수 — 시험용
    #[cfg(test)]
    pub fn entries(&self) -> usize {
        self.map.len()
    }

    /// (메모로 답한 수, 다시 판정한 수) — 시험·측정용
    #[cfg(test)]
    pub fn stats(&self) -> (u64, u64) {
        self.counts
    }
}

#[cfg(test)]
#[path = "ask_cache_tests.rs"]
mod tests;
