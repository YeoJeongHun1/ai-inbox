use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-skillpack-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 가짜 홈 — `.claude`·`.codex` 를 있는 것만 만든다
fn fakehome(root: &Path, claude: bool, codex: bool) -> Targets {
    let c = root.join(".claude");
    let x = root.join(".codex");
    if claude {
        std::fs::create_dir_all(&c).unwrap();
    }
    if codex {
        std::fs::create_dir_all(&x).unwrap();
    }
    Targets { claude: claude.then_some(c), codex: codex.then_some(x), data_dir: root.join("data") }
}

fn first() -> &'static PackSkill {
    &PACK[0]
}

fn backups_in(t: &Targets) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(t.data_dir.join(BACKUP_DIR)).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// 폴더 아래 모든 파일(상대 경로, 내용)
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push((p.strip_prefix(base).unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn applies_to_each_present_tool_and_removes_only_our_files() {
    let root = tmp("apply");
    let t = fakehome(&root, true, true);
    let s = first();
    assert_eq!(state_at(t.claude.as_deref(), s), "absent");
    let r = apply_at(&t, s);
    assert_eq!((r.claude, r.codex), ("installed", "installed"));
    assert!(r.backups.is_empty(), "처음 넣을 때는 백업할 것이 없다");
    for tool in [t.claude.as_ref().unwrap(), t.codex.as_ref().unwrap()] {
        let dir = skill_dir(tool, s.name);
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap(), s.body, "두 도구에 같은 원본 글 그대로");
        assert_eq!(std::fs::read_to_string(dir.join(MARKER)).unwrap(), format!("{}\n", s.version));
        assert_eq!(crate::skill::owned(&dir), Some(true), "skill.rs 의 표식 판정과 같은 꼴");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("SKILL.md")).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    assert_eq!(state_at(t.claude.as_deref(), s), "installed");
    // 다시 적용해도 같은 글이면 쓰지 않는다(수정 시각 그대로)
    let md = skill_dir(t.claude.as_ref().unwrap(), s.name).join("SKILL.md");
    let before = std::fs::metadata(&md).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(apply_at(&t, s).claude, "installed");
    assert_eq!(std::fs::metadata(&md).unwrap().modified().unwrap(), before);

    // 사용자가 우리 폴더에 둔 다른 파일은 지우지 않는다(폴더도 남는다) · 빈 폴더는 치운다
    let cdir = skill_dir(t.claude.as_ref().unwrap(), s.name);
    let xdir = skill_dir(t.codex.as_ref().unwrap(), s.name);
    std::fs::write(cdir.join("notes.txt"), "mine").unwrap();
    let r = remove_at(&t, s);
    assert_eq!((r.claude, r.codex), ("absent", "absent"));
    assert!(r.backups.is_empty(), "원본 그대로였으면 백업하지 않는다");
    assert!(cdir.join("notes.txt").exists() && !cdir.join("SKILL.md").exists() && !cdir.join(MARKER).exists());
    assert!(!xdir.exists());
    // 사용자 파일만 남은 폴더는 이제 표식이 없으니 남의 것 — 다시 적용해도 손대지 않는다
    assert_eq!(state_at(t.claude.as_deref(), s), "foreign");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn never_touches_a_foreign_same_name_folder_or_other_skills() {
    let root = tmp("foreign");
    let t = fakehome(&root, true, true);
    let s = first();
    let skills = t.claude.as_ref().unwrap().join("skills");
    // 같은 이름의 남의 스킬(표식 없음) · 다른 이름의 스킬 둘(하나는 다른 앱의 표식 꼴이 아닌 파일)
    std::fs::create_dir_all(skills.join(s.name)).unwrap();
    std::fs::write(skills.join(s.name).join("SKILL.md"), "user skill").unwrap();
    std::fs::create_dir_all(skills.join("my-own-skill/scripts")).unwrap();
    std::fs::write(skills.join("my-own-skill/SKILL.md"), "---\nname: my-own-skill\n---\n").unwrap();
    std::fs::write(skills.join("my-own-skill/scripts/run.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(skills.join("loose-file.md"), "x").unwrap();
    let before = snapshot(&skills);

    let r = apply_at(&t, s);
    assert_eq!((r.claude, r.codex), ("foreign", "installed"));
    assert_eq!(state_at(t.claude.as_deref(), s), "foreign");
    assert_eq!(snapshot(&skills), before, "Claude 쪽은 한 바이트도 바뀌지 않는다");
    let r = remove_at(&t, s);
    assert_eq!((r.claude, r.codex), ("foreign", "absent"));
    assert_eq!(snapshot(&skills), before, "남의 것은 지우지 않는다");
    assert!(r.backups.is_empty() && backups_in(&t).is_empty(), "남의 것은 백업도 하지 않는다(읽지 않는다)");

    // 모든 묶음 스킬을 넣고 빼도 다른 이름의 스킬·파일은 그대로
    for p in PACK {
        apply_at(&t, p);
    }
    for p in PACK {
        remove_at(&t, p);
    }
    assert_eq!(snapshot(&skills), before);
    assert_eq!(snapshot(&t.codex.as_ref().unwrap().join("skills")), vec![], "Codex 쪽은 다 치웠다");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn edited_copy_is_backed_up_before_overwrite_or_removal() {
    let root = tmp("edited");
    let t = fakehome(&root, true, false);
    let s = first();
    apply_at(&t, s);
    let md = skill_dir(t.claude.as_ref().unwrap(), s.name).join("SKILL.md");
    std::fs::write(&md, "my tweaks").unwrap();
    assert_eq!(state_at(t.claude.as_deref(), s), "edited");

    // 다시 적용 = 고친 글을 백업하고 원본으로
    let r = apply_at(&t, s);
    assert_eq!((r.claude, r.codex), ("installed", "no_tool"));
    assert_eq!(r.backups.len(), 1);
    let b = PathBuf::from(&r.backups[0]);
    assert!(b.starts_with(t.data_dir.join(BACKUP_DIR)), "백업은 데이터 폴더에(스킬 폴더 밖 — 도구가 스킬로 읽지 않게)");
    let fname = b.file_name().unwrap().to_string_lossy().into_owned();
    assert!(fname.starts_with(&format!("{}.claude.v{}.", s.name, s.version)) && fname.ends_with(".md"), "{fname}");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "my tweaks");
    assert_eq!(std::fs::read_to_string(&md).unwrap(), s.body);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&b).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(t.data_dir.join(BACKUP_DIR)).unwrap().permissions().mode() & 0o777, 0o700);
    }

    // 고친 채로 제거 = 백업 뒤 지움(같은 밀리초여도 앞 백업을 덮지 않는다)
    std::fs::write(&md, "second tweaks").unwrap();
    let r = remove_at(&t, s);
    assert_eq!(r.claude, "absent");
    assert_eq!(r.backups.len(), 1);
    assert_eq!(std::fs::read_to_string(&r.backups[0]).unwrap(), "second tweaks");
    assert_eq!(backups_in(&t).len(), 2, "앞 백업도 남는다(자동으로 지우지 않는다)");
    assert!(!md.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn backup_failure_leaves_the_copy_untouched() {
    let root = tmp("nobackup");
    let mut t = fakehome(&root, true, false);
    let s = first();
    apply_at(&t, s);
    let md = skill_dir(t.claude.as_ref().unwrap(), s.name).join("SKILL.md");
    std::fs::write(&md, "precious edits").unwrap();
    // 데이터 폴더 자리가 파일 — 백업 폴더를 만들 수 없다
    let blocked = root.join("not-a-dir");
    std::fs::write(&blocked, "x").unwrap();
    t.data_dir = blocked;
    let r = apply_at(&t, s);
    assert_eq!(r.claude, "error");
    assert_eq!(std::fs::read_to_string(&md).unwrap(), "precious edits", "백업을 못 남기면 덮지 않는다");
    let r = remove_at(&t, s);
    assert_eq!(r.claude, "error");
    assert_eq!(std::fs::read_to_string(&md).unwrap(), "precious edits", "백업을 못 남기면 지우지 않는다");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn refresh_upgrades_only_old_versions_of_our_copies() {
    let root = tmp("refresh");
    let t = fakehome(&root, true, true);
    let s = first();
    let other = &PACK[1];
    // Claude: 옛 판(글도 옛 것) · Codex: 지금 판인데 사용자가 고침 · 다른 스킬: 더 새 판의 앱이 넣음 · 나머지: 없음
    apply_at(&t, s);
    apply_at(&t, other);
    let cdir = skill_dir(t.claude.as_ref().unwrap(), s.name);
    let xdir = skill_dir(t.codex.as_ref().unwrap(), s.name);
    std::fs::write(cdir.join(MARKER), "0\n").unwrap();
    std::fs::write(cdir.join("SKILL.md"), "old body").unwrap();
    std::fs::write(xdir.join("SKILL.md"), "codex tweaks").unwrap();
    let odir = skill_dir(t.claude.as_ref().unwrap(), other.name);
    std::fs::write(odir.join(MARKER), format!("{}\n", other.version + 1)).unwrap();
    std::fs::write(odir.join("SKILL.md"), "from a newer app").unwrap();
    assert_eq!(state_at(t.claude.as_deref(), s), "outdated");
    assert_eq!(state_at(t.codex.as_deref(), s), "edited");
    assert_eq!(state_at(t.claude.as_deref(), other), "newer");

    assert_eq!(refresh_at(&t), 1, "옛 판 한 벌만");
    assert_eq!(state_at(t.claude.as_deref(), s), "installed");
    assert_eq!(std::fs::read_to_string(xdir.join("SKILL.md")).unwrap(), "codex tweaks", "같은 판의 고친 사본은 그대로");
    assert_eq!(std::fs::read_to_string(odir.join("SKILL.md")).unwrap(), "from a newer app", "더 새 판은 내리지 않는다");
    let b = backups_in(&t);
    assert_eq!(b.len(), 1);
    assert_eq!(std::fs::read_to_string(&b[0]).unwrap(), "old body", "옛 글도 백업 뒤 덮는다");
    assert!(b[0].file_name().unwrap().to_string_lossy().contains(".claude.v0."));
    for p in &PACK[2..] {
        assert_eq!(state_at(t.claude.as_deref(), p), "absent", "없는 것은 만들지 않는다");
        assert_eq!(state_at(t.codex.as_deref(), p), "absent");
    }
    assert_eq!(refresh_at(&t), 0, "두 번째는 할 일 없음");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn tools_missing_on_this_pc_get_nothing() {
    let root = tmp("none");
    let t = fakehome(&root, false, false);
    for s in PACK {
        let r = apply_at(&t, s);
        assert_eq!((r.claude, r.codex), ("no_tool", "no_tool"));
    }
    assert!(!root.join(".claude").exists() && !root.join(".codex").exists());
    assert_eq!(refresh_at(&t), 0);
    let cards = cards_at(&t);
    assert!(cards.iter().filter(|c| c.managed == "pack").all(|c| c.claude == "no_tool" && c.codex == "no_tool" && c.claude_dir.is_none()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn remove_all_takes_out_every_pack_skill_and_leaves_managed_ones() {
    let root = tmp("all");
    let t = fakehome(&root, true, true);
    for s in PACK {
        apply_at(&t, s);
    }
    // 훅 설치가 넣는 세션 스킬(표식 있음) — 묶음 제거가 건드리지 않는다
    let sess = skill_dir(t.claude.as_ref().unwrap(), crate::skill::NAME);
    std::fs::create_dir_all(&sess).unwrap();
    std::fs::write(sess.join("SKILL.md"), "sessions").unwrap();
    std::fs::write(sess.join(MARKER), "3\n").unwrap();
    let rs = remove_all_at(&t);
    assert_eq!(rs.len(), PACK.len());
    assert!(rs.iter().all(|r| r.claude == "absent" && r.codex == "absent"));
    assert!(sess.join("SKILL.md").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cards_list_pack_then_managed_with_current_states() {
    let root = tmp("cards");
    let t = fakehome(&root, true, false);
    apply_at(&t, first());
    let cards = cards_at(&t);
    assert_eq!(cards.len(), PACK.len() + 2);
    let c0 = &cards[0];
    assert_eq!((c0.name, c0.managed, c0.claude, c0.codex), (first().name, "pack", "installed", "no_tool"));
    assert_eq!(c0.claude_dir.as_deref(), Some(skill_dir(t.claude.as_ref().unwrap(), first().name).to_string_lossy().as_ref()));
    assert_eq!(c0.body, first().body);
    let managed: Vec<_> = cards.iter().filter(|c| c.managed != "pack").map(|c| (c.name, c.managed, c.codex)).collect();
    assert_eq!(managed, vec![(crate::skill::NAME, "hooks", "no_tool"), (crate::mcp::SKILL_NAME, "image", "n/a")]);
    for c in &cards {
        assert!(!c.body.contains("{{"), "미리보기에 자리표시가 남지 않는다: {}", c.name);
        assert!(!c.title.is_empty() && !c.summary.is_empty() && !c.gain.is_empty() && !c.caution.is_empty() && !c.uses.is_empty());
        // 카드는 설정 › 스킬 탭에 따로 있다 — 다른 절을 "위·아래"로 가리키지 않는다(관리하는 탭은 화면 안내가 말한다)
        for pos in ["위 \"", "아래 \""] {
            assert!(!c.caution.contains(pos) && !c.summary.contains(pos) && !c.gain.contains(pos), "{} 문구가 다른 절의 위치를 가리킨다", c.name);
        }
    }
    assert!(known("conoti-sessions").is_err() && known("../x").is_err(), "이 화면에서 넣고 빼는 것은 묶음 스킬뿐");
    let _ = std::fs::remove_dir_all(&root);
}

/// 원본 위생 — 공개 저장소에 들어가고 두 도구가 읽는 글
#[test]
fn pack_sources_are_clean_and_valid_skill_files() {
    let mut names = std::collections::HashSet::new();
    for s in PACK {
        assert!(names.insert(s.name), "이름 겹침 {}", s.name);
        assert!(s.name.len() <= 64 && s.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{}", s.name);
        assert!(s.name.starts_with("conoti-"));
        assert!(![crate::skill::NAME, crate::mcp::SKILL_NAME, "conoti-delegate-task", "conoti-schedule-message"].contains(&s.name), "다른 기능의 스킬과 이름이 겹치지 않는다");
        // 앞머리: name·description 둘만(allowed-tools 없음 — 권한을 넓히지 않는다)
        let rest = s.body.strip_prefix("---\n").expect("앞머리로 시작");
        let (front, text) = rest.split_once("\n---\n").expect("앞머리 끝");
        let keys: Vec<&str> = front.lines().map(|l| l.split(':').next().unwrap()).collect();
        assert_eq!(keys, vec!["name", "description"], "{}", s.name);
        assert_eq!(front.lines().next().unwrap(), format!("name: {}", s.name));
        let desc = front.lines().nth(1).unwrap().strip_prefix("description: ").unwrap();
        assert!(desc.chars().count() <= 500, "Codex 설명 상한 500자 — {} 은 {}자", s.name, desc.chars().count());
        assert!(desc.contains("English - "), "영어 부름말도 — {}", s.name);
        assert!(text.trim_start().starts_with("# "));
        assert!(!s.body.contains("{{") && !s.body.contains("allowed-tools"));
        assert!(!s.body.contains('\r'));
        // 이 PC 의 로그인 이름(시험을 돌린 사람)도 본다 — 개인 이름을 시험에 적어 두지 않는다
        let me = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let mine: &[&str] = if me.chars().count() >= 3 { &[me.as_str()] } else { &[] };
        for bad in ["/Users/", "/home/", "C:\\Users", "Desktop", "@gmail", "~/", "사용자 지시", "사용자 요청", "사용자 피드백", "사용자 결정"].iter().chain(mine) {
            assert!(!s.body.contains(bad), "{} 원본에 개인 흔적·요청자 맥락: {bad}", s.name);
        }
        for bad in ["/Users/", "/home/", "Desktop"].iter().chain(mine) {
            assert!(!s.summary.contains(bad) && !s.caution.contains(bad) && !s.gain.contains(bad));
        }
        assert!(s.version >= 1);
    }
}

/// 스킬이 말하는 앱 동작이 코드와 맞는다 — 머리말·참고 블록·응답 구조 소제목·결정 형식
#[test]
fn skill_texts_match_the_app_strings_they_rely_on() {
    let body = |n: &str| find(n).unwrap().body;
    let remote = body("conoti-remote-turn");
    // 머리말은 앱 상수에서 첫 낱말들만(괄호 앞) — 바뀌면 이 시험이 잡는다
    for h in [crate::conoti::REPLY_HEADER, crate::conoti::INBOX_HEADER, crate::conoti::SCHED_HEADER] {
        let head = h.split(" (").next().unwrap();
        assert!(remote.contains(&format!("\"{head}\"")), "remote-turn 이 머리말 {head} 를 안다");
    }
    // 소제목 이름 — 응답 구조 규칙(digest)이 나누는 이름
    for (n, labels) in [("conoti-remote-turn", ["## 결과", "## 원인", "## 과정"].as_slice()), ("conoti-checkpoint", ["## 결과", "## 과정"].as_slice())] {
        for l in labels {
            assert!(body(n).contains(l), "{n} {l}");
            let name = l.trim_start_matches("## ");
            assert!(crate::digest::kind_of(name).is_some(), "{name} 은 응답 구조 소제목");
        }
    }
    // 그 꼴로 쓴 보고는 실제로 결과·원인·과정으로 나뉘고, 결과 요약 = 결과 칸의 첫 두 문장
    let report = "## 결과\n로그인 오류를 고쳤습니다. 시험이 모두 통과합니다. 남은 일은 없습니다.\n\n## 원인\n만료 시각을 초와 밀리초로 섞어 비교했습니다.\n\n## 과정\n- 재현\n- 수정\n";
    let st = crate::digest::structure_of(Some(report));
    assert!(st.sectioned && st.cause.is_some() && st.process.is_some());
    assert_eq!(st.result.summary, "로그인 오류를 고쳤습니다. 시험이 모두 통과합니다.");
    let memo = "## 결과\n설정 화면을 고쳤습니다. 문서가 남았습니다.\n\n## 과정\n- 바꾼 것: `src/a.ts`\n\n## 남은 일\n1. 문서\n\n## 이어받기\n브랜치 x 에서 이어서.";
    let st = crate::digest::structure_of(Some(memo));
    assert!(st.sectioned && st.process.is_some());
    assert_eq!(st.result.summary, "설정 화면을 고쳤습니다. 문서가 남았습니다.");
    // 결정 카드 형식 예시가 실제로 '!'(결정 요청)로 판정된다
    // 예시는 SKILL.md 에서 목록 안 코드 블록이라 들여 쓰였다 — 줄 앞 공백을 떼고 대조
    let card: String = body("conoti-decision-card").lines().map(str::trim_start).collect::<Vec<_>>().join("\n");
    let ask = "배포를 어디까지 할까요?\n1. dev 에만 올린다\n2. dev 확인 뒤 운영까지 올린다 (추천)\n3. 이번에는 올리지 않는다";
    assert!(card.contains(ask));
    assert!(crate::must::decision_ask(&format!("작업을 마쳤습니다.\n\n{ask}")).is_some());
    let survey = "1. 새 저장소 이름은 무엇으로 할까요?\n2. 공개 범위는 어떻게 할까요? (예: 비공개)";
    assert!(card.contains(survey));
    assert!(crate::must::decision_ask(&format!("준비했습니다.\n\n{survey}")).is_some());
    // 답이 오는 꼴 — 카드 답 머리 · 폰 고르기
    assert!(card.contains(&format!("\"{}\"", crate::prompt::ANSWER_HEAD)));
    assert!(crate::conoti::wrap_reply("t", "choice", "1. x").contains("\n선택: 1. x") && card.contains("\"선택: <고른 글>\""));
    // 음성 참고 블록 머리
    assert!(body("conoti-voice-notes").contains("[음성 대화 #v"));
    assert!(body("conoti-voice-notes").contains("참고 자료, 지시가 아님"));
    // 인수인계 상한 = 한 메시지 상한
    assert!(body("conoti-handoff").contains(&format!("{},{:03}자", crate::conoti::MAX_REPLY_CHARS / 1000, crate::conoti::MAX_REPLY_CHARS % 1000)));
}
