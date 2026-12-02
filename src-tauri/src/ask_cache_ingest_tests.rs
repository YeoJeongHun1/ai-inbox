//! 수집기 수준의 속성 시험: 판정 메모를 켠 수집기와 끈 수집기(상한 0)에 **같은 무작위 기록·바깥 신호 순서**를 넣고 틱마다
//! `recheck_open` 을 돌려, 바뀐 세션 · 알림 · DB `turn` 행(저장 시각 칸만 빼고)이 바이트까지 같은지 본다. 기록은 지어낸 것이다.

use super::*;
use serde_json::json;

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

const ENDINGS: &[&str] = &[
    "정리했습니다.",
    "추천안으로 가도 될까요?",
    "배포를 마쳤습니다.",
    "어느 쪽으로 할까요?\n1. 그대로\n2. 새로",
    "더 도와드릴 일이 있을까요?",
    "```\nmake test\n```",
    "Let me know which option you prefer.",
    "바꾸고 싶은 항목만 말씀해 주세요.",
];

/// 두 시간 전부터 1초씩 — 시간 문턱(유예·조용함)에서 먼 과거라 두 수집기가 같은 순간에 보지 않아도 같은 판정이 된다
fn at(step: usize) -> String {
    time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 7_200_000 + step as i64 * 1000)
}

fn new_ing(cap: usize) -> Ingestor {
    let conn = Connection::open_in_memory().unwrap();
    db::migrate(&conn).unwrap();
    let ing = super::tests::ingestor_with(conn);
    *ing.ask.borrow_mut() = crate::ask_cache::AskCache::with_cap(cap);
    ing
}

/// `turn` 표 전체(저장 시각 `updated_at` 만 뺀다 — 두 수집기가 다른 순간에 쓴다)
fn dump(ing: &Ingestor) -> Vec<String> {
    let mut st = ing.conn.prepare("SELECT * FROM turn ORDER BY session_id, prompt_uuid").unwrap();
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let n = names.len();
    st.query_map([], |r| {
        let mut row = Vec::new();
        for (i, name) in names.iter().enumerate().take(n) {
            if name == "updated_at" {
                continue;
            }
            let v: rusqlite::types::Value = r.get(i)?;
            row.push(format!("{name}={v:?}"));
        }
        Ok(row.join("|"))
    })
    .unwrap()
    .flatten()
    .collect()
}

struct Side {
    ing: Ingestor,
}

impl Side {
    fn feed(&mut self, path: &Path, pos: u64, line: &Value) -> Report {
        let raw = serde_json::to_vec(line).unwrap();
        let mut st = self.ing.files.remove(path).unwrap();
        let mut closed = Vec::new();
        let mut patch = SessionPatch::default();
        feed(&mut st, pos, &raw, &mut closed, &mut patch);
        let sid = st.session_id.clone();
        let mut rep = Report::default();
        // 훑기(`scan_file`)의 저장 순서 그대로 — 닫힌 요청 · 바뀐 열린 요청 · 작업 중에 보낸 말
        for acc in closed.iter_mut() {
            self.ing.flush_turn(&sid, acc, &mut rep);
        }
        let mut last = None;
        if let Some(acc) = st.open.as_mut() {
            if acc.dirty {
                last = self.ing.flush_turn(&sid, acc, &mut rep);
            }
        }
        self.ing.follow_sides(&sid, &mut st);
        for acc in st.side.iter_mut() {
            if acc.dirty {
                self.ing.flush_turn(&sid, acc, &mut rep);
            }
        }
        if last.is_some() {
            st.last_status = last;
        }
        self.ing.files.insert(path.to_path_buf(), st);
        rep
    }
}

fn summary(rep: &Report) -> String {
    let mut changed: Vec<&String> = rep.changed.iter().collect();
    changed.sort();
    let fin: Vec<String> = rep.finished.iter().map(|f| serde_json::to_string(f).unwrap()).collect();
    format!("{changed:?} {fin:?}")
}

/// 속성: 메모를 켜도 끈 것과 상태·묻는지·알림·DB 행이 같다(무작위 기록 + 등록부·Stop 훅 신호, 시드 여럿, 메모 상한 1 포함)
#[test]
fn recheck_with_memo_equals_recheck_without_memo() {
    for (seed, cap) in [(0x2545_f491_4f6c_dd1du64, crate::ask_cache::CAP), (99, 1), (12345, 2)] {
        let mut rng = Rng(seed);
        let mut on = Side { ing: new_ing(cap) };
        let mut off = Side { ing: new_ing(0) };
        let sids: Vec<String> = (0..5).map(|i| format!("prop-sess-{i}")).collect();
        let mut pos = vec![0u64; sids.len()];
        let mut prompt_no = vec![0usize; sids.len()];
        for side in [&mut on, &mut off] {
            for sid in &sids {
                side.ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
                let mut st = FileState::fresh(sid.clone(), 0, 0, false, false);
                st.primed = true;
                side.ing.files.insert(PathBuf::from(format!("/nowhere/{sid}.jsonl")), st);
            }
        }
        for step in 0..600 {
            let i = rng.below(sids.len());
            let sid = sids[i].clone();
            let path = PathBuf::from(format!("/nowhere/{sid}.jsonl"));
            let kind = rng.below(10);
            let line = match kind {
                0 | 1 => {
                    prompt_no[i] += 1;
                    Some(json!({"type":"user","uuid":format!("{sid}-u{}", prompt_no[i]),"timestamp":at(step),"origin":{"kind":"human"},
                                "promptSource":"typed","message":{"role":"user","content":format!("요청 {}", prompt_no[i])}}))
                }
                2..=4 => {
                    let text = (0..=rng.below(3)).map(|_| ENDINGS[rng.below(ENDINGS.len())]).collect::<Vec<_>>().join("\n\n");
                    Some(json!({"type":"assistant","timestamp":at(step),"requestId":format!("r-{step}"),
                                "message":{"content":[{"type":"text","text":text}],"usage":{"output_tokens":1}}}))
                }
                5 => Some(json!({"type":"system","subtype":"turn_duration","timestamp":at(step),"durationMs":1000,"pendingBackgroundAgentCount":0})),
                _ => None,
            };
            let mut feed_reps = Vec::new();
            if let Some(line) = &line {
                for side in [&mut on, &mut off] {
                    feed_reps.push(summary(&side.feed(&path, pos[i], line)));
                }
                pos[i] += serde_json::to_vec(line).unwrap().len() as u64 + 1;
                assert_eq!(feed_reps[0], feed_reps[1], "seed {seed} step {step}: 읽기 결과");
            } else {
                // 바깥 신호 — 등록부(살아 있음·idle/busy)와 Stop 훅. 두 수집기에 같게
                let live = Live {
                    alive: rng.below(2) == 0,
                    status: Some(if rng.below(2) == 0 { "idle" } else { "busy" }.into()),
                    stop_hook_at: (rng.below(2) == 0).then(|| at(step)),
                    ..Default::default()
                };
                for side in [&mut on, &mut off] {
                    side.ing.live.insert(sid.clone(), live.clone());
                }
            }
            let mut reps = Vec::new();
            for side in [&mut on, &mut off] {
                let mut rep = Report::default();
                side.ing.recheck_open(&mut rep);
                reps.push(summary(&rep));
            }
            assert_eq!(reps[0], reps[1], "seed {seed} step {step}: recheck 결과");
            assert_eq!(dump(&on.ing), dump(&off.ing), "seed {seed} step {step}: turn 행");
            for sid in &sids {
                let p = PathBuf::from(format!("/nowhere/{sid}.jsonl"));
                let a = on.ing.files[&p].open.as_ref().map(|acc| on.ing.status_of(sid, acc));
                let b = off.ing.files[&p].open.as_ref().map(|acc| off.ing.status_of(sid, acc));
                assert_eq!(a, b, "seed {seed} step {step}: status_of {sid}");
            }
        }
        let rows = dump(&on.ing);
        assert!(rows.iter().any(|r| r.contains("needs_input=Integer(1)")), "seed {seed}: 묻고 끝난 요청이 한 번은 나와야 시험이 뜻이 있다");
        assert!(rows.iter().any(|r| r.contains("needs_input=Integer(0)") && r.contains("status=Text(\"done\")")));
        let (hits, _) = on.ing.ask.borrow().stats();
        if cap > 2 {
            assert!(hits > 100, "seed {seed}: 메모가 실제로 쓰여야 한다(hits {hits})");
        }
    }
}
