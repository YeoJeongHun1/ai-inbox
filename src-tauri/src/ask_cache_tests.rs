//! 판정 메모(`ask_cache`)가 `text::asks_user` 를 그대로 돌려주는지 — 무작위 순서·같은 길이 고침·상한 밀어내기에서도.
//! 글은 모두 지어낸 것이다.

use super::*;
use crate::text;

/// 시험용 의사 난수(시드 고정 — 실패하면 같은 순서로 다시 돈다)
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// 묻는 끝·묻지 않는 끝·선택지·코드 블록·영어가 섞인 조각
const PIECES: &[&str] = &[
    "정리했습니다.",
    "추천안으로 가도 될까요?",
    "바꾸고 싶은 항목만 말씀해 주세요.",
    "배포를 마쳤습니다.",
    "어느 쪽으로 할까요?\n1. 그대로 둔다\n2. 새로 만든다",
    "왜 느렸을까요? 캐시가 비어 있었습니다.",
    "더 도와드릴 일이 있을까요?",
    "```\nls -la\n```",
    "Let me know which option you prefer.",
    "Let me know if you have any questions.",
    "- 목록 하나\n- 목록 둘",
    "진행할까요?\n추천은 A입니다.",
    "정해 주세요.\n재시작은 지시가 있을 때만 하겠습니다.",
    "",
    "\n\n",
];

/// 응답을 한 걸음 바꾼다 — 그대로 · 덧붙임 · 통째로 바꿈 · 자름 · **같은 바이트 길이로 바꿈**(물음표 ↔ 마침표)
fn mutate(rng: &mut Rng, cur: &str) -> String {
    match rng.below(6) {
        0 | 1 => cur.to_string(),
        2 => format!("{cur}\n\n{}", PIECES[rng.below(PIECES.len())]),
        3 => PIECES[rng.below(PIECES.len())].to_string(),
        4 => {
            let mut cut = rng.below(cur.len() + 1);
            while !cur.is_char_boundary(cut) {
                cut -= 1;
            }
            cur[..cut].to_string()
        }
        _ => {
            if cur.contains('?') {
                cur.replacen('?', ".", 1)
            } else {
                cur.replacen('.', "?", 1)
            }
        }
    }
}

/// 속성: 어떤 순서로 묻든, 어떤 상한이든 메모의 답 == 정규식으로 바로 판정한 답
#[test]
fn memo_matches_direct_judgement_on_random_sequences() {
    for (seed, cap) in [(0x9e37_79b9_7f4a_7c15u64, CAP), (7, 3), (11, 1), (13, 0), (17, 16)] {
        let mut rng = Rng(seed);
        let mut memo = AskCache::with_cap(cap);
        let sids = ["s-a", "s-b", "s-c"];
        let turns = ["u1", "u2", "u3", "pos-4"];
        let mut cur: std::collections::HashMap<(usize, usize), String> = Default::default();
        for step in 0..4000 {
            let k = (rng.below(sids.len()), rng.below(turns.len()));
            let before = cur.get(&k).cloned().unwrap_or_default();
            let next = mutate(&mut rng, &before);
            cur.insert(k, next.clone());
            let got = memo.asks_user(sids[k.0], turns[k.1], &next);
            assert_eq!(got, text::asks_user(&next), "seed {seed} cap {cap} step {step}: {next:?}");
        }
        let (hits, misses) = memo.stats();
        if cap >= 12 {
            assert!(hits > 1000, "메모가 실제로 쓰여야 한다(seed {seed}): hits {hits} misses {misses}");
        }
        if cap == 0 {
            assert_eq!(hits, 0, "상한 0 = 메모 끔");
        }
    }
}

#[test]
fn unchanged_response_is_answered_from_the_memo() {
    let mut memo = AskCache::default();
    let r = "정리했습니다.\n\n추천안으로 가도 될까요?";
    assert!(memo.asks_user("s", "u1", r));
    assert!(memo.asks_user("s", "u1", r));
    assert!(memo.asks_user("s", "u1", r));
    assert_eq!(memo.stats(), (2, 1));
}

/// 같은 바이트 길이로 끝만 바뀐 응답(물음표 → 마침표)도 다시 판정한다 — 길이만 보면 틀린다(해시가 잡는다)
#[test]
fn same_length_edit_is_judged_again() {
    let mut memo = AskCache::default();
    let ask = "작업을 마쳤습니다.\n이대로 배포할까요?";
    let done = "작업을 마쳤습니다.\n이대로 배포할까요.";
    assert_eq!(ask.len(), done.len());
    assert!(memo.asks_user("s", "u1", ask));
    assert!(!memo.asks_user("s", "u1", done));
    assert!(memo.asks_user("s", "u1", ask));
    assert_eq!(memo.stats(), (0, 3));
}

/// 같은 요청 ID 가 다른 세션에 있어도 서로의 답을 쓰지 않는다
#[test]
fn turn_ids_are_scoped_by_session() {
    let mut memo = AskCache::default();
    assert!(memo.asks_user("s-a", "pos-1", "고를까요?"));
    assert!(!memo.asks_user("s-b", "pos-1", "끝났습니다."));
    assert!(memo.asks_user("s-a", "pos-1", "고를까요?"));
    assert_eq!(memo.stats(), (1, 2));
}

/// 상한: 항목 수는 상한을 넘지 않고, 자주 쓰는 항목은 밀려나지 않는다(LRU)
#[test]
fn cap_bounds_entries_and_keeps_recently_used() {
    let mut memo = AskCache::with_cap(64);
    let hot = "이대로 진행할까요?";
    memo.asks_user("hot", "u", hot);
    for i in 0..10_000 {
        memo.asks_user("cold", &format!("u{i}"), "끝났습니다.");
        assert!(memo.entries() <= 64, "상한 초과: {}", memo.entries());
        if i % 8 == 0 {
            memo.asks_user("hot", "u", hot);
        }
    }
    let (hits_before, _) = memo.stats();
    assert!(memo.asks_user("hot", "u", hot));
    assert_eq!(memo.stats().0, hits_before + 1, "자주 쓴 항목은 남아 있어야 한다");
}

#[test]
fn zero_cap_never_memoizes() {
    let mut memo = AskCache::with_cap(0);
    for _ in 0..5 {
        assert!(memo.asks_user("s", "u", "고를까요?"));
    }
    assert_eq!(memo.stats(), (0, 5));
    assert_eq!(memo.entries(), 0);
}
