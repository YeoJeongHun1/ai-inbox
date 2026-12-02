import type { TurnEdits } from "./diff";
import type { ModelDigest } from "./digest";
import type { PAnswer, PQuestion } from "./prompt";
import type { TidyAnalysis, TidyApplied, TidyStatus } from "./sessionTidy";
import type { CtlField, CtlPick, CtlView } from "./sessionCtl";
import { invoke } from "@tauri-apps/api/core";
import { phoneReply } from "./headers";

export type Status = "running" | "background" | "waiting" | "done" | "interrupted" | "stopped";

/** 세션을 만든 도구 */
export type Agent = "claude" | "codex";
export const AGENT_LABEL: Record<Agent, string> = { claude: "Claude Code", codex: "Codex" };

/** /clear 로 끝난 대화의 처리 — purge 삭제 예약 · keep 이력으로 보관 · ask 아직 안 정함(자동 삭제 없음) */
export type EndedState = "purge" | "keep" | "ask";

export interface Ended {
  cleared_at: string;
  state: EndedState;
  /** 삭제 예정 시각(state = purge) */
  purge_at: string | null;
  /** 사용자가 안내를 확인·결정했나 — false 면 결정 안내 대상 */
  asked: boolean;
}

/** 요청 태그 표식 — auto(규칙) · manual(사용자) · ai(모델 제안 — 받아들이기 전) */
export interface TurnTag {
  id: number;
  state: "auto" | "manual" | "ai";
}

export interface TagRule {
  id: number;
  kind: "path" | "keyword";
  pattern: string;
  source: "user" | "default" | "suggested" | "hook";
}

export interface TagInfo {
  id: number;
  name: string;
  color: string;
  /** 작은 태그(종류 표식) — 사이드바·대표 태그에서 뒤로 */
  minor: boolean;
  turns: number;
  rules: TagRule[];
  /** `#태그` 로 직접 지목한 횟수 */
  hashtag_uses: number;
  /** `#태그` 로 쓰는 이름을 낱말 규칙으로 승격하자는 제안(그 낱말) */
  promote: string | null;
}

export interface TagOverview {
  tags: TagInfo[];
  untagged: number;
  total: number;
  ai_pending: number;
}

export interface SessionTags {
  /** [태그 id, 이 세션에서 붙은 요청 수] */
  tags: [number, number][];
  untagged: number;
  total: number;
}

/** 태그로 거르기 — tags 중 하나라도(all=false) 또는 모두(all=true) 가진 요청, untagged 는 태그 없는 요청 포함 */
export interface TagFilter {
  tags: number[];
  untagged: boolean;
  all: boolean;
}
export const NO_FILTER: TagFilter = { tags: [], untagged: false, all: false };
export const filterActive = (f: TagFilter) => f.tags.length > 0 || f.untagged;

export interface FolderSuggestion {
  name: string;
  pattern: string;
  turns: number;
  depth: number;
  path: string;
}

export interface RuleCandidate {
  kind: "path";
  pattern: string;
  path: string;
}

export interface TagAiStatus {
  enabled: boolean;
  consent: boolean;
  /** 지금 쓰게 될 구독 서비스(마지막 감지 기준) — 없으면 null */
  active: LlmProvider | null;
  model: string;
  calls_today: number;
  /** 이력 검색과 함께 쓰는 하루 상한 — null 이면 제한 없음 */
  daily_cap: number | null;
}

export interface TagAiPending {
  turn_id: number;
  session_id: string;
  session_name: string;
  seq: number;
  prompt: string;
  tag_id: number;
}

export interface SessionItem {
  id: string;
  name: string;
  named: boolean;
  project_dir: string | null;
  project_name: string | null;
  git_branch: string | null;
  live_status: string | null;
  pinned: boolean;
  cost_usd: number | null;
  model: string | null;
  turns: number;
  unread: number;
  attention: number;
  active: number;
  last_turn_id: number;
  last_status: Status;
  last_needs_input: boolean;
  last_origin: string | null;
  last_preview: string;
  /** 마지막 결과가 답을 기다리면 그 묻는 줄(Rust `text::ask_line`) — 목록 줄이 미리보기 대신 보인다(옛 판은 없음) */
  last_ask?: string | null;
  last_from_ai: boolean;
  last_at: string | null;
  agent: Agent;
  ended: Ended | null;
  /** 대표 태그 id(요청 태그에서 파생 — 큰 태그·요청 수 순, 최대 3) */
  tags: number[];
  /** 반드시 답해야 할 사항 수(Rust `must`, 읽음과 무관). 옛 판은 없음 */
  must?: number;
  /** 그중 가장 오래된 항목의 한 줄 */
  must_ask?: string | null;
}

/** 응답 요약 설정(src-tauri/src/digest.rs `DigestStatus`) */
export interface DigestStatus {
  enabled: boolean;
  calls_today: number;
  /** 하루 상한 — null 이면 제한 없음(설정에서 바꾼다) */
  daily_cap: number | null;
  /** 하루 상한의 기본값 · 정할 수 있는 최댓값 */
  cap_default: number;
  cap_max: number;
  /** 이보다 짧은 응답은 모델을 부르지 않는다(규칙 요약) */
  min_chars: number;
  /** 세션이 Claude 면 이 모델로 — usable 은 감지 전이면 null · reason 은 요약 스레드가 이 공급자를 쉬는 이유 */
  claude: DigestProvider;
  codex: DigestProvider;
  /** 저장된 모델 요약 수("저장된 모델 요약 지우기") */
  stored: number;
}

export interface DigestProvider {
  usable: boolean | null;
  model: string;
  /** 쓸 수 없어 쉬는 이유(고정 문구) — 쉬는 동안만 */
  reason: string | null;
  /** 쉬는 끝 시각(ISO) */
  rest_until: string | null;
  /** 마지막으로 요약에 성공한 시각(ISO) */
  ok_at: string | null;
}

export interface Turn {
  id: number;
  seq: number;
  origin: string | null;
  prompt_source: string | null;
  peer_name: string | null;
  prompt_at: string;
  prompt_text: string | null;
  slash_command: string | null;
  understanding: string | null;
  summary: string | null;
  response_text: string | null;
  status: Status;
  needs_input: boolean;
  ended_at: string | null;
  last_activity_at: string | null;
  duration_ms: number | null;
  active_ms: number | null;
  ttfr_ms: number | null;
  model: string | null;
  effort: string | null;
  api_calls: number;
  input_tokens: number;
  output_tokens: number;
  thinking_tokens: number;
  cache_create_5m: number;
  cache_create_1h: number;
  cache_read: number;
  web_search: number;
  web_fetch: number;
  context_tokens: number;
  tool_calls: number;
  files_changed: number;
  subagent_count: number;
  /** 아직 도는 백그라운드 하위 수(입력칸 위 알약 · 옛 앱은 칸 없음) */
  subs_live?: number;
  /** 하위 완료 뒤 부모가 자동으로 이어 쓴 횟수 */
  followups?: number;
  task_notifications: number;
  error_count: number;
  pending_bg: number;
  cwd: string | null;
  git_branch: string | null;
  plan_json: string | null;
  read_at: string | null;
  starred: boolean;
  last_step: [string, string | null, string | null] | null;
  /** 요청에 붙은 이미지 id (본문 끝의 경로 목록을 떼어 낸 것) */
  atts: string[];
  /** 요청에 참고로 붙여 보낸 음성 대화 노트 번호(본문 끝의 참고 블록을 떼어 낸 것 — 0.13.0) */
  voice?: number[];
  /** 요청 태그(뗀 것 제외) */
  tags: TurnTag[];
  /** 가벼운 모델이 만든 응답 요약(설정에서 켰을 때만 · 지금 응답에 대한 것만). 없으면 규칙 요약(src/digest.ts) */
  digest?: ModelDigest | null;
}

export interface SessionHeader {
  id: string;
  name: string;
  named: boolean;
  project_dir: string | null;
  project_name: string | null;
  git_branch: string | null;
  live_status: string | null;
  cc_version: string | null;
  model: string | null;
  cost_usd: number | null;
  lines_added: number | null;
  lines_removed: number | null;
  first_at: string | null;
  last_at: string | null;
  transcript_path: string | null;
  pinned: boolean;
  /** 보관한 세션 — 목록·폰에 없다(보관한 뒤 새 요청·결과가 오면 저절로 돌아온다) */
  archived: boolean;
  turns: number;
  unread: number;
  active_ms: number;
  output_tokens: number;
  input_total: number;
  api_calls: number;
  resume_command: string;
  /** Windows 에서만: 셸별 이어가기 명령(없으면 빈 배열) */
  resume_shells?: { shell: "powershell" | "cmd" | "bash"; command: string }[];
  /** 폰 답: 0 받음 · 1 막음 */
  conoti_mode: number;
  channel_live: boolean;
  /** 입력창에서 보내면: live 바로 · queue 일하는 중(끝나면) · approve 권한 승인 대기 · connecting 다시 잇는 중 · resume 꺼진 세션 이어서 실행 · terminal 대기 훅 미설치 */
  send_mode: SendMode;
  /** 실행 중인 백그라운드 세션을 터미널에서 여는 명령 */
  attach_command: string | null;
  agent: Agent;
  ended: Ended | null;
}

export interface CodexStatus {
  /** Codex 기록도 모으나(설정) */
  enabled: boolean;
  /** codex 실행 파일 — 없으면 새 작업·꺼진 세션 이어서 실행을 못 한다(모으기는 된다) */
  bin: string | null;
  version: string | null;
  sessions_dir: string;
  found: boolean;
  sessions: number;
  /** 지금 열려 있는 Codex 세션 수(Windows 는 null — 알 수 없음) */
  live: number | null;
  /** 1회성 요청(codex exec) 처리 — 0 세션으로 · 1 알림만(기본) · 2 무시 (`src/oneshot.ts`) */
  oneshot: number;
}

export type SendMode = "live" | "queue" | "approve" | "connecting" | "resume" | "terminal";

/** 폰에서 받은 음성 대화 하나(Rust voice::NoteView) — 이 PC 의 DB 에만 있다. 글은 서식 없는 텍스트로만 그린다 */
export interface VoiceNote {
  id: number;
  /** 보낸 기기 이름(연결 해제한 기기면 없음) */
  device_name: string | null;
  started_at: string;
  last_at: string;
  ended_at: string | null;
  updated_at: string;
  n_turns: number;
  n_chars: number;
  /** pending 다음 요청에 붙음 · attached 붙여 보냄 · skipped 붙이지 않음 · blocked 붙이는 순간 막힘 */
  ref_state: "pending" | "attached" | "skipped" | "blocked";
  /** 붙여 보낸 말로 시작된 요청 */
  ref_turn: number | null;
  ref_seq: number | null;
  /** 끝났나(끝 표지 · 또는 30분 새 턴 없음) */
  done: boolean;
  /** 첫 말 앞부분(한 줄) */
  preview: string;
}

export interface VoiceTurn {
  i: number;
  role: "user" | "assistant" | "other";
  text: string;
  ts: string | null;
}

export interface VoiceTurnsPage {
  turns: VoiceTurn[];
  more: boolean;
}

/** 아직 요청으로 잡히지 않은 보낸 말 */
export interface OutboxItem {
  rid: string;
  text: string | null;
  state: "confirm" | "delivering" | "delivered" | "handled" | "rejected";
  note: string | null;
  at: string;
  from_phone: boolean;
  atts: AttMeta[];
  /** 답장이면 대상 요청 번호·부분 */
  quote: { seq: number; part: QuotePart } | null;
  /** 예약 전송이 시각이 되어 넣은 말 */
  sched?: boolean;
  /** 답 카드(본문 선택지·설문)에서 보낸 답 — 보내지 못하면 답 카드에서 고쳐 다시 보낸다([다시 쓰기]로 입력창에 옮기지 않는다) */
  answer?: boolean;
}

export type AttSize = "thumb" | "view" | "orig";

/** 첨부 이미지 한 장 (Rust attach::Meta) */
export interface AttMeta {
  id: string;
  mime: string;
  bytes: number;
  width: number;
  height: number;
  name: string | null;
  source: "desktop" | "phone";
  created_at: string;
}

export interface Page<T> {
  items: T[];
  has_more: boolean;
}

export interface TurnHit {
  turn_id: number;
  session_id: string;
  session_name: string;
  prompt_at: string;
  status: Status;
  origin: string | null;
  prompt: string;
  snippet: string;
  snippet_in: "prompt" | "summary" | "response" | "session";
  atts: string[];
  /** 보관한 세션의 요청 */
  archived: boolean;
  tags: TurnTag[];
}

/** 기록 창 "세션" 탭의 줄 */
export interface SessionRow {
  id: string;
  name: string;
  project_name: string | null;
  turns: number;
  first_at: string | null;
  last_at: string | null;
  archived: boolean;
  pinned: boolean;
  live: boolean;
  active: number;
  unread: number;
}

export type SessionScope = "visible" | "archived" | "all";

export interface SentMessage {
  rid: string;
  session_id: string | null;
  session_name: string | null;
  text: string;
  state: OutboxItem["state"];
  note: string | null;
  at: string;
  from_phone: boolean;
  device_name: string | null;
  result_turn: number | null;
  atts: AttMeta[];
}

export interface ArchiveImage extends AttMeta {
  used_in: { rid: string; session_id: string | null; session_name: string | null; at: string; text: string; from_phone: boolean }[];
}

export interface ArchiveStats {
  messages: number;
  images: number;
  image_bytes: number;
  /** 목록에 있는 세션 · 보관한 세션 */
  sessions: number;
  archived: number;
  /** 한 번에 정리해도 되는 것 — 요청 1개 이하 · 30일 넘게 조용함 */
  tidy_short: number;
  tidy_idle: number;
}

export interface ChatPage {
  session: SessionHeader;
  turns: Turn[];
  has_more: boolean;
}

export interface Step {
  seq: number;
  at: string | null;
  kind: "text" | "tool" | "task" | "compact" | "error" | "interrupt" | "continue" | "summary" | "ask";
  name: string | null;
  text: string | null;
}

export interface SubRow {
  agent_type: string | null;
  description: string | null;
  background: boolean;
  started_at: string | null;
  ended_at: string | null;
  duration_ms: number | null;
  /** running | completed | failed | stopped | unknown — 옛 줄은 null(끝 시각으로 가늠 · subagentView.ts) */
  status?: string | null;
  /** 알림이 알려 준 하위 토큰(표시용 — 요청 토큰에 더하지 않는다) */
  tokens?: number | null;
  /** 알림 요약 한 줄 */
  result?: string | null;
  /** Claude agentId — 승인 카드(PromptView.agent_id)와 잇는다 */
  agent_key?: string | null;
}

/** 승인 카드 요청자 줄 — 하위 에이전트의 요청일 때만 */
export interface PromptAgentLine {
  desc: string | null;
  depth: number | null;
  shape: string | null;
  turn_seq: number | null;
  turn_at: string | null;
}

export interface HookRow {
  event: string;
  at: string;
  detail: Record<string, unknown> | null;
}

export interface TurnDetail {
  turn: Turn;
  session: SessionHeader;
  steps: Step[];
  tools: [string, number][];
  files: [string, number][];
  subagents: SubRow[];
  hooks: HookRow[];
  prev_id: number | null;
  next_id: number | null;
  next_prompt: string | null;
  next_at: string | null;
}

export interface Counts {
  unread: number;
  attention: number;
  active: number;
  /** 이력으로 보관한 세션 수(이력 탭) */
  kept: number;
  /** /clear 됐는데 아직 확인하지 않은 세션 수 */
  undecided: number;
  /** 반드시 답해야 할 사항(보관한 세션 포함 · 읽음과 무관) */
  must?: number;
}

export interface ClearRow {
  id: string;
  name: string;
  project_name: string | null;
  turns: number;
  last_at: string | null;
  ended: Ended;
}

export interface ClearOverview {
  purge: number;
  keep: number;
  ask: number;
  undecided: number;
  next_purge_at: string | null;
  retention_days: number;
  grace_days: number;
  default_state: EndedState;
  purged_sessions: number;
}

export type LlmProvider = "claude" | "codex";

export interface CliInfo {
  installed: boolean;
  version: string | null;
  /** true 로그인 · false 로그인 안 됨 · null 알 수 없음 */
  logged_in: boolean | null;
  login_kind: string | null;
  safe_mode: boolean;
}

export interface LlmDetection {
  claude: CliInfo;
  codex: CliInfo;
  at_ms: number;
}

export interface HistoryStatus {
  enabled: boolean;
  consent: boolean;
  /** 설정한 공급자 */
  provider: "auto" | LlmProvider;
  /** 지금 실제로 쓰게 될 공급자(마지막 감지 기준) — 없으면 모델 없이 찾기만 */
  active: LlmProvider | null;
  detection: LlmDetection | null;
  model_claude: string;
  model_codex: string;
  model: string;
  calls_today: number;
  /** 하루 상한(요청 태그 제안과 함께 센다) — null 이면 제한 없음(설정에서 바꾼다) */
  daily_cap: number | null;
  /** 하루 상한의 기본값 · 정할 수 있는 최댓값 */
  cap_default: number;
  cap_max: number;
  /** 이전 버전이 저장한 API 키 파일이 남아 있다(더는 쓰지 않음) */
  legacy_key: boolean;
}

export interface HistoryMsg {
  role: "user" | "assistant";
  content: string;
}

export interface HistorySource {
  n: number;
  session_id: string;
  turn_id: number;
  seq: number;
  at: string;
  session_name: string;
  project: string | null;
  ended: EndedState | null;
  prompt: string;
  cited: boolean;
  tags: TurnTag[];
}

export interface HistoryAnswer {
  text: string;
  sources: HistorySource[];
  model: string | null;
  hits: number;
  ms: number;
  range: [string, string] | null;
}

// ── 예약 전송(0.10.0) ──

export type SchedPolicy = "interrupt" | "after_work" | "after_quiet";
export type SchedMissed = "run_once" | "skip" | "within";
export type SchedWhen = { kind: "after"; min: number } | { kind: "at"; local: string; tz: string };

export interface SchedRun {
  occurrence_at: string;
  /** pending · deferred · fired · delivered · handled · held · missed · failed · cancelled */
  state: string;
  reason: string | null;
  note: string | null;
  reply_id: string | null;
}

export interface SchedItem {
  id: string;
  session_id: string;
  session_name: string;
  text: string;
  quote: QuotePart | null;
  turn_id: number | null;
  created_at: string;
  updated_at: string;
  rev: number;
  kind: "once" | "after";
  tz: string;
  next_due_at: string | null;
  on_missed: SchedMissed;
  missed_within_min: number | null;
  busy_policy: SchedPolicy | null;
  state: "active" | "done" | "cancelled" | "paused";
  run: SchedRun | null;
  atts: AttMeta[];
  warnings?: string[];
  /** 훅이 남긴 세션의 권한 모드(모르면 null) · 예약 시 사전 준비 안내가 필요한가 */
  perm?: string | null;
  sched_warn?: boolean;
}

/** 세션 권한 분류(bypass = 전부 허용) — Rust `sched::perm_kind` 와 같은 값 */
export type PermKind = "bypass" | "auto" | "accept_edits" | "default" | "plan" | "dont_ask" | "unknown";
export interface PermInfo {
  perm: string | null;
  kind: PermKind;
  dismissed: boolean;
  warn: boolean;
  notice: boolean;
}

export interface SchedNew {
  session_id: string;
  text: string;
  atts: string[];
  quote_turn: number | null;
  quote_part: QuotePart | null;
  when: SchedWhen;
  on_missed: SchedMissed;
  missed_within_min: number | null;
  busy_policy: SchedPolicy | null;
}

export interface SchedEdit {
  rev: number;
  text: string;
  atts: string[];
  when: SchedWhen;
  on_missed: SchedMissed;
  missed_within_min: number | null;
  busy_policy: SchedPolicy | null;
}

export interface SchedWindow {
  id: number;
  name: string;
  /** 월(1)~일(64) 비트 */
  days: number;
  start: string;
  end: string;
  tz: string;
  enabled: boolean;
}

export interface SchedSettings {
  paused: boolean;
  busy_default: SchedPolicy;
  perm: "default" | "allowlist";
  allow: { session_id: string; name: string }[];
  windows: SchedWindow[];
  rules: { id: number; scope: "session" | "tag"; key: string; action: SchedPolicy; label: string }[];
  active: number;
  held: number;
}

export const POLICY_LABEL: Record<SchedPolicy, string> = {
  interrupt: "바로 끼움(일하는 중이어도 도구 사이에)",
  after_work: "작업이 끝난 뒤",
  after_quiet: "방해금지 시간이 끝난 뒤",
};

export interface HookStatus {
  settings_path: string;
  installed_events: string[];
  missing_events: string[];
  /** 실행 중인 세션에 말을 넣는 대기 훅이 빠진 이벤트 */
  wake_missing: string[];
  stale_command: string | null;
  /** 훅은 있는데 첨부 이미지 폴더 읽기 허용이 빠짐 */
  read_missing: boolean;
  /** 훅은 있는데 허용 확인·질문 훅(PermissionRequest)이 지금 앱으로 걸려 있지 않음("다시 설치"로 더한다) */
  permit_missing: boolean;
  /** 허용 확인 훅은 걸려 있는데 꼴이 옛것(제한 시간이 다름 · 같은 줄이 여럿) — 앱의 긴 대기가 중간에 끊길 수 있다(옛 앱은 칸 없음) */
  permit_outdated?: boolean;
  command: string;
  /** 이미지 위임 MCP 등록·스킬(실제 설정을 볼 때만) */
  image?: ImageInstall;
}

/** 이미지 위임 설치 상태 — mcp·skill: installed · stale · foreign · absent · no_tool · error */
export interface ImageInstall {
  mcp: string;
  skill: string;
  enabled: boolean;
  /** 폰에서도 허용·거부 받기(`setting.image_phone`, 기본 켬) — 기기 관리 권한이 있는 기기만(폰 연결 규격 §4-9) */
  phone: boolean;
}

/** 스킬 카드 — Rust `skill_pack::Card`. 도구별 상태: installed · absent · outdated · newer · edited · foreign · no_tool · n/a */
export interface SkillCard {
  name: string;
  title: string;
  summary: string;
  /** 쓰는 앱 기능 */
  uses: string[];
  gain: string;
  caution: string;
  /** SKILL.md 원문(미리보기) */
  body: string;
  version: number;
  /** pack = 이 카드에서 넣고 뺌 · hooks = 훅 설치가 함께 · image = 이미지 위임 켜기가 함께 */
  managed: "pack" | "hooks" | "image";
  claude: string;
  codex: string;
  claude_dir: string | null;
  codex_dir: string | null;
}

/** 스킬 넣기·빼기 한 번의 결과 — Rust `skill_pack::OpResult` */
export interface SkillOpResult {
  name: string;
  claude: string;
  codex: string;
  /** 덮거나 지우기 전에 남긴 사본(데이터 폴더 `skill-backups/`) */
  backups: string[];
}

export interface SkillPackReply {
  result: SkillOpResult;
  cards: SkillCard[];
}

/** 이미지 위임 요청(허용 창 · 세션에 전하지 못한 결과) — Rust `image_job::JobView` */
export interface ImageJob {
  id: string;
  session_id: string;
  session_name: string;
  /** 부모 프로세스 등록부와 시작 시각으로 확인한 세션인가 */
  verified: boolean;
  prompt: string;
  size: string;
  out_name: string;
  state: "pending" | "approved" | "running" | "done" | "failed" | "denied" | "expired";
  created_ms: number;
  files: string[];
  error: string | null;
  notify: "" | "tool" | "queued" | "delivered" | "held" | "dismissed";
  /** [허용]을 막는 까닭(과금 게이트 · 꺼 둠) */
  gate: string | null;
  billing: string;
  route: string;
  privacy: string;
  /** 답한 곳 — desktop · phone · auto(항상 허용) */
  decided_by?: string;
  /** 항상 허용이 켜져 있는데 이 요청이 허용 창으로 온 까닭(또는 되돌린 까닭) */
  auto_note?: string;
}

/** 이미지 항상 허용 — 최근 자동 처리 한 건(Rust `image_auto::AutoItem`) */
export interface AutoItem {
  id: string;
  session_name: string;
  state: ImageJob["state"];
  decided_ms: number;
  finished_ms: number | null;
  /** 요청 글 첫 줄 80자 */
  prompt: string;
  files: string[];
  error: string | null;
}

/** 기능 하나의 제한 풀기(Rust `allow_store::Limits`) — 허용 창으로 처리할 때도 적용. 기본은 모두 풀지 않음(depth 1) */
export interface Limits {
  /** 하루 실행 상한 없음 */
  daily_off: boolean;
  /** 열린 요청 상한 없음 */
  open_off: boolean;
  /** API 키 과금 허용(구독 로그인 게이트 끔 · 키 변수를 지우지 않음) */
  api_key: boolean;
  /** 작업 위임 깊이 — 1(기본) · 2 · 3 · 0(무제한). 이미지는 늘 1 */
  depth: number;
}

/** 켜기 창에서 마지막으로 고른 값(Rust `allow_store::Pick`) — 다음 켜기 창에 미리 채운다 */
export interface AutoPick {
  all: boolean;
  session_id: string;
  span: string;
  /** null = 무제한 */
  cap: number | null;
  rate_off: boolean;
  screen_off: boolean;
  unverified_in: boolean;
  files: boolean;
  write_in: boolean;
  codex_in: boolean;
}

/** 켜 둔 상태의 저장(Rust `allow_store::PersistView`) — 서명한 파일 · 안내 */
export interface PersistView {
  ok: boolean;
  /** keychain · credential · file · "" */
  kind: string;
  /** 복원 거절 · 저장 실패 안내(없으면 null) */
  note: string | null;
}

/** 경고에 넘기는 "더 푼 것"(Rust `image_auto::Loose` 의 일부) */
export interface LooseExtra {
  screen_off: boolean;
  unverified_in: boolean;
  write_in?: boolean;
  codex_in?: boolean;
  limits: Limits;
}

/** 이미지 항상 허용 상태(Rust `image_auto::Status`) — 켜 둔 상태는 서명한 파일에 저장돼 앱을 다시 켜도 이어진다 */
export interface AutoStatus {
  on: boolean;
  /** 멈춘 까닭 — burst(5분 안 연속) · cap(오늘 자동 상한) */
  paused: "burst" | "cap" | null;
  pause_text: string | null;
  all: boolean;
  session_id: string;
  session_name: string;
  since_ms: number;
  /** 끝 시각 — 켜져 있고 무기한이면 null(꺼져 있으면 0) */
  until_ms: number | null;
  span: "" | "1h" | "8h" | "today" | "forever";
  /** 오늘 자동 상한 — 켜져 있고 무제한이면 null */
  cap: number | null;
  /** 과속 방지(1분·5분 수)를 껐나 */
  rate_off: boolean;
  /** 개인정보 검사를 껐나(옛 판 응답에는 없을 수 있다) */
  screen_off?: boolean;
  /** 확인 안 된 세션 포함 */
  unverified_in?: boolean;
  /** 기능의 제한 풀기(늘 — 꺼져 있어도) */
  limits?: Limits;
  /** 지금 푼 것의 경고 줄 */
  loose?: string[];
  /** 마지막으로 고른 값 */
  last?: AutoPick | null;
  persist?: PersistView;
  open_per_session?: number;
  open_total?: number;
  used_today: number;
  daily_cap: number;
  per_min: number;
  burst_n: number;
  burst_min: number;
  spans: string[];
  caps: number[];
  cap_default: number;
  recent: AutoItem[];
}

/** 켜기 창의 경고(문구의 정본은 Rust `image_auto::warning`) */
export interface AutoWarning {
  /** 모든 세션일 때만 — 맨 위 더 강한 경고 */
  strong: string | null;
  /** 제한을 푼 것(무기한 · 무제한 · 과속 방지 끄기)마다 한 줄 — 고르지 않았으면 빈 배열 */
  loose: string[];
  lines: string[];
  limits: string;
  /** 직접 쳐야 하는 확인 문구 */
  phrase: string;
}

export interface AutoSessionPick {
  id: string;
  name: string;
  live: boolean;
  last_at: string | null;
}

export interface AutoEnableReq {
  all: boolean;
  session_id: string | null;
  span: "1h" | "8h" | "today" | "forever";
  cap: number;
  /** 자동 처리 상한 없음 — 참이면 cap 은 보지 않는다 */
  unlimited: boolean;
  /** 과속 방지 끄기 */
  rate_off: boolean;
  screen_off?: boolean;
  unverified_in?: boolean;
  /** 켜면서 함께 바꿀 제한 풀기 */
  limits?: Limits;
  typed: string;
}

/** 작업 위임(Claude ↔ Codex, 0.13.0) — 첨부 파일 하나(요청자 프로젝트 기준 상대 경로) */
export interface DelegateAttach {
  path: string;
  bytes: number;
  sha256: string;
  text: string;
}

/** 분담 정책 추천의 요약(Rust `delegate_job::PolicyNote`) */
export interface DelegatePolicyNote {
  best: "claude" | "codex" | null;
  for_caller: "delegate" | "self" | null;
  rule: string;
  reasons: string[];
}

/** 작업 위임 요청(허용 창 · 세션에 전하지 못한 결과) — Rust `delegate_job::JobView` */
export interface DelegateJob {
  id: string;
  from: "claude" | "codex";
  to: "claude" | "codex";
  session_id: string;
  session_name: string;
  verified: boolean;
  folder: string;
  kind: string;
  kind_label: string;
  scope: "text" | "files" | "write";
  scope_note: string;
  task: string;
  context: string;
  files: DelegateAttach[];
  effort: "low" | "medium" | "high";
  limit_min: number;
  state: ImageJob["state"];
  created_ms: number;
  result: string | null;
  out_files: string[];
  error: string | null;
  /** file = 세션에 넣지 않음(파일·도구로만) · seen = Codex 대화가 결과 알림으로 턴을 시작함 · left = Codex 대기열에 남음(다시 넣지 않음) */
  notify: ImageJob["notify"] | "file" | "seen" | "left";
  /** Codex 결과 알림을 넣지 않은 까닭 코드(unbound·conflict·desktop·origin·closed·unknown …) */
  push_note?: string;
  /** 못 넣은 결과에 [다시 보내기]를 보일까 */
  resend_ok?: boolean;
  /** 못 넣은 Codex 결과의 까닭 문구 */
  hold_note?: string | null;
  gate: string | null;
  billing: string;
  route: string;
  privacy: string;
  decided_by?: string;
  auto_note?: string;
  policy?: DelegatePolicyNote;
  pick_note?: string;
  /** 개인정보·경로·주소 꼴이 보인 곳 */
  pii?: string;
}

/** 분담 정책 추천(Rust `delegate_policy::Rec`) */
export interface DelegateRec {
  kind: string;
  caller: "claude" | "codex";
  best: "claude" | "codex" | null;
  for_caller: "delegate" | "self" | null;
  rule: string;
  reasons: string[];
  usage: { tool: "claude" | "codex"; left: number | null; five_left: number | null; week_left: number | null; at: string | null }[];
}

/** 작업 위임 설정(Rust `delegate_job::Settings`) */
export interface DelegateSettings {
  flags: { claude: boolean; codex: boolean; auto_pick: boolean };
  phone: boolean;
  install: { claude_mcp: string; claude_skill: string; codex_mcp: string; codex_skill: string };
  rules: { kind: string; label: string; pref: "claude" | "codex" | null; why: string }[];
  kinds: string[];
  daily_cap: number;
  used_today: number;
  /** 제한 풀기(하루 실행 상한 · 열린 요청 상한 · API 키 과금 · 위임 깊이) */
  limits?: Limits;
  /** Codex 위임 결과를 대화에 알려 주기(기본 켬) */
  codex_notify: boolean;
  /** Codex 설정 파일 사본 저장 위치·마지막 켜기/끄기 안내(Rust `codex_cfg::View` — 내용은 싣지 않음) */
  codex_cfg?: CodexCfgView;
}

/** Codex 설정 파일 사본(Rust `codex_cfg::View`) */
export interface CodexCfgView {
  dir: string;
  keep: number;
  count: number;
  latest: string | null;
  note: CodexCfgNote | null;
}

/** 마지막 Codex 등록·해제 결과(Rust `codex_cfg::Note`) — 앱 메모리에만 */
export interface CodexCfgNote {
  ev: "saved" | "differs" | "backup_failed";
  file: string | null;
  lines: number;
}

/** 작업 항상 허용 상태(Rust `delegate_auto::Status`) — 서명한 파일에 저장돼 앱을 다시 켜도 이어진다 */
export interface DelegateAutoStatus {
  on: boolean;
  paused: "burst" | "cap" | null;
  pause_text: string | null;
  all: boolean;
  files: boolean;
  session_id: string;
  session_name: string;
  since_ms: number;
  /** 끝 시각 — 켜져 있고 무기한이면 null(꺼져 있으면 0) */
  until_ms: number | null;
  span: "" | "1h" | "8h" | "forever";
  /** 오늘 자동 상한 — 켜져 있고 무제한이면 null */
  cap: number | null;
  rate_off: boolean;
  screen_off?: boolean;
  unverified_in?: boolean;
  write_in?: boolean;
  codex_in?: boolean;
  limits?: Limits;
  loose?: string[];
  last?: AutoPick | null;
  persist?: PersistView;
  open_per_session?: number;
  open_total?: number;
  /** 위임 깊이 고르기 값(0 = 무제한) */
  depths?: number[];
  used_today: number;
  daily_cap: number;
  per_min: number;
  burst_n: number;
  burst_min: number;
  spans: string[];
  caps: number[];
  cap_default: number;
  recent: { id: string; session_name: string; kind: string; state: ImageJob["state"]; decided_ms: number; finished_ms: number | null; task: string; result: string | null; error: string | null }[];
}

/** 작업 항상 허용 켜기 창의 경고(정본은 Rust `delegate_auto::warning`) */
export interface DelegateAutoWarning {
  strong: string[];
  /** 제한을 푼 것마다 한 줄 */
  loose: string[];
  lines: string[];
  limits: string;
  phrase: string;
}

export interface DelegateEnableReq {
  all: boolean;
  session_id: string | null;
  span: "1h" | "8h" | "forever";
  cap: number;
  /** 자동 처리 상한 없음 — 참이면 cap 은 보지 않는다 */
  unlimited: boolean;
  /** 과속 방지 끄기 */
  rate_off: boolean;
  files: boolean;
  screen_off?: boolean;
  unverified_in?: boolean;
  write_in?: boolean;
  codex_in?: boolean;
  limits?: Limits;
  typed: string;
}

/** 화면에 늘 보이는 버전·빌드 시각(정보 창·설정 공용) */
export interface About {
  version: string;
  /** "YYYY-MM-DD HH:mm" — 빌드한 PC 의 시각 */
  build_time: string;
  schema_version: number;
  data_dir: string;
}

export interface AppInfo {
  version: string;
  data_dir: string;
  db_path: string;
  db_bytes: number;
  projects_dir: string;
  sessions: number;
  turns: number;
  installed_at: string | null;
  hook_last_at: string | null;
  backfill_days: number;
  notify: boolean;
  notify_body: boolean;
  notify_min_sec: number;
  /** 알림 뒤 30초 안에 앱으로 돌아오면 그 세션 열기(기본 켬) — 이전 판 백엔드는 값이 없다 */
  notice_jump?: boolean;
  /** 1회성 요청(claude -p) 처리 — 0 세션으로 · 1 알림만(기본) · 2 무시 (`src/oneshot.ts` · Codex 몫은 CodexStatus.oneshot) */
  oneshot_claude: number;
  /** 허용 확인·질문 대기: 자리 비움 · 그 밖 모드 대기(초) · manual 모드 대기(초) */
  prompt_away: boolean;
  prompt_wait_other: number;
  prompt_wait_manual: number;
  /** 하위 에이전트 확인 창을 터미널에 먼저 띄우기(`setting.prompt_agent_terminal`, 기본 꺼짐 = 앱·폰 먼저 · 긴 대기). 옛 앱은 칸 없음 */
  prompt_agent_terminal?: boolean;
  /** 대기 시간 선택지(초) — Rust `prompt::WAIT_*_CHOICES` 한 곳에서 온다(검증·훅 상한·문서와 같은 값) */
  prompt_wait_other_choices: number[];
  prompt_wait_manual_choices: number[];
  /** 허용 확인·질문을 폰에서도 답하기(`setting.prompt_phone`, 기본 켬 — 저장값 없을 때 · 폰 연결 규격 §4-11). 기기 관리 권한이 있는 기기만 */
  prompt_phone?: boolean;
  /** 권한 창의 "항상 허용" 선택지 보이기(`setting.prompt_always`, 기본 켬 — 저장값 없을 때). 끄면 PC 카드·폰 모두 안 보인다(옛 앱은 칸 없음) */
  prompt_always?: boolean;
  /** 허용 확인 훅 자동 맞추기 저장값 — null 없음(기본 켬) · true · false(옛 앱은 칸 없음) */
  permit_auto?: boolean | null;
  /** 허용 확인 훅 자동 맞추기가 지금 켜져 있나(저장값 없음 = 켬) */
  permit_auto_on?: boolean;
  /** 폰에서 대화 압축·비우기 받기(`setting.cmd_phone`, 기본 켬 — 폰 연결 규격 §4-12) · 비우기도(`setting.cmd_phone_clear`, 기본 켬 — 저장값 없을 때). 기기 관리 권한 기기만 */
  cmd_phone?: boolean;
  cmd_phone_clear?: boolean;
  /** 폰에서 세션 설정(모드·모델·effort) 보기·바꾸기(`setting.ctl_phone`, 기본 켬 — 폰 연결 규격 §4-13). 기기 관리 권한 기기만 */
  ctl_phone?: boolean;
  /** 폰이 전부 허용으로 바꾼 세션으로 가는 폰 말은 PC 확인(`setting.ctl_phone_confirm`, 기본 켬) */
  ctl_phone_confirm?: boolean;
  /** 세션 설정을 실행 중인 터미널 세션(tmux)에 바로 넣기(`setting.ctl_live`, 기본 켬 — Rust `session_live.rs`) */
  ctl_live?: boolean;
}

/** 세션 명령(대화 압축·비우기 — `slash.rs`, 폰 규격 §4-12 와 같은 모양) */
export type SlashCmd = "compact" | "clear";
export type SlashWhere = "ended" | "bg" | "terminal" | "busy" | "codex" | "running";
export interface SlashCmdItem {
  cmd: SlashCmd;
  ok: boolean;
  /** 못 하는 까닭(폰 reason_code 와 같은 이름)과 문구 */
  why?: string;
  note?: string;
}
export interface SlashJob {
  cmd: SlashCmd;
  phase: "running" | "done" | "failed";
  at: string;
  end?: string;
  by: "desktop" | "phone";
  mine: boolean;
  note: string;
  pre?: number;
  post?: number;
  new_sid?: string;
}
export interface SkillItem {
  name: string;
  desc: string;
  src: "user" | "command" | "project" | "codex";
  /** 입력창에 넣을 글 — Claude 는 "/이름 ", Codex 는 "$이름 " */
  insert: string;
}
export interface SlashView {
  sid: string;
  session: string;
  agent: "claude" | "codex";
  where: SlashWhere;
  last: string;
  cmds: SlashCmdItem[];
  job: SlashJob | null;
  skills: SkillItem[];
  skills_more: boolean;
}

/** 허용 확인 훅 자동 맞추기 안내(Rust `api::PermitOffer`) */
export interface PermitOffer {
  /** 맞춰야 한다(빠짐 · 옛 꼴) */
  needed: boolean;
  /** 앱 안 띠로 물어야 한다(필요 ∧ 저장값 없음 — 시작 때 맞추지 못한 경우) */
  ask: boolean;
  reason: "missing" | "outdated" | null;
  /** 저장값 — null 없음(기본 켬) · true · false */
  auto: boolean | null;
  /** 지금 켜져 있나(옛 앱은 칸 없음) */
  on?: boolean;
  /** 저장값 없이(기본으로) 앱이 permit 한 줄을 맞췄다 — 한 번 알린다 */
  notice?: boolean;
}

/** "CLI 설정 따르기"(src-tauri/src/cli_prefs.rs) — 빈 값·null = 덮어쓰지 않음 */
export interface CliPrefs {
  follow: boolean;
  claude_mode: string | null;
  claude_model: string | null;
  codex_sandbox: string | null;
  codex_model: string | null;
}

export interface CliPrefsView {
  prefs: CliPrefs;
  /** 덮어쓰기로 고를 수 있는 값 — 전권(bypassPermissions · danger-full-access)은 없다 */
  claude_modes: string[];
  codex_sandboxes: string[];
  /** 사용자 CLI 설정 파일에 적힌 값(표시용 — 프로젝트 설정은 폴더마다 다름) */
  seen: { claude_mode: string | null; claude_model: string | null; codex_model: string | null; codex_sandbox: string | null };
}

// ── 응답 대기 요청(src-tauri/src/prompt.rs) ───────────────────────────

/** "항상 허용" 선택지의 한 항목(Rust `prompt_always::Line`) — Claude Code 가 준 제안 그대로 */
export interface PromptAlwaysLine {
  /** addRules · addDirectories · setMode */
  type: "addRules" | "addDirectories" | "setMode";
  /** session · localSettings · projectSettings · userSettings · cliArg */
  dest: string;
  dest_label: string;
  /** 설정 파일에 남는다 */
  persist: boolean;
  behavior: string | null;
  /** 규칙 글(`도구(내용)` 원문 그대로) · 폴더 경로 · 모드 이름 */
  items: string[];
  broad: boolean;
  text: string;
}

/** "항상 허용" 선택지(Rust `prompt_always::Offer`) — 터미널 창의 "Yes, and don't ask again" 줄과 같은 목록 한 묶음 */
export interface PromptAlways {
  digest: string;
  /** 제안 목록 원문 JSON 글 */
  raw: string;
  lines: PromptAlwaysLine[];
  /** 폰 범위로 따진 단계: session(이 세션만) · persist(저장·모드 바꾸기) · pc(넓은 단계 — 넓은 규칙·넓게 푸는 모드·저장되는 모드·cliArg·위험 등급 C, 폰은 범위 3 "모두"에서만) */
  need: "session" | "persist" | "pc";
  persist: boolean;
  mode: string | null;
  warn: string[];
  /** 한 번 더 누르는 확인이 필요(저장 · 모드 바꾸기 · 넓은 규칙) */
  confirm: boolean;
  pc_why: string[];
}

/** 설정 화면의 폰 한 대 — "항상 허용" 범위 0 끔 · 1 이 세션만 · 2 저장까지 · 3 모두(저장값이 없을 때의 기본) */
export interface PromptAlwaysPhone {
  pid: string;
  name: string;
  scope: number;
  /** 지금 허용 확인에 답할 수 있는 기기인가(설정 켬 · 기기 관리 권한) */
  eligible: boolean;
}

/** 허용 확인 카드의 칸 하나 — 인자 원문 그대로(숨은 글자만 ⟨U+…⟩ 로 드러냄 · 자르지 않음) */
export interface PromptSection {
  key: string;
  label: string;
  text: string;
  /** 모델이 쓴 설명(보조) */
  model_note: boolean;
}

export interface AskOption {
  label: string;
  description: string | null;
}

export interface AskQuestion {
  question: string;
  header: string | null;
  options: AskOption[];
  multi: boolean;
  /** 민감해 보이는 질문 — 직접 입력 칸을 가린다 */
  secret: boolean;
}

export type PromptState = "waiting" | "confirm" | "answered" | "cancelled" | "expired" | "elsewhere" | "gone";

/** 훅으로 받은 요청 하나 — 허용 확인(allow) · 질문 도구(choice) */
export interface PromptItem {
  id: string;
  session_id: string;
  session_name: string;
  kind: "allow" | "choice";
  state: PromptState;
  decision: string | null;
  tool_name: string | null;
  grade: "A" | "B" | "C" | null;
  reasons: string[];
  mode: string | null;
  /** 앱이 답을 기다리는 동안 터미널 창이 뜨지 않을 수 있다 — manual 밖 모드의 하위 에이전트 · 모르는 모드(본 대화는 모드와 상관없이 함께 떠 있다) */
  blocks_terminal: boolean;
  /** 답한 곳 — desktop · phone(폰 허용 확인 — 규격 §4-11) · null(옛 앱은 칸 없음) */
  answered_by?: string | null;
  created_at: string;
  expires_at: string | null;
  digest: string | null;
  sections: PromptSection[];
  hidden_chars: boolean;
  questions: AskQuestion[];
  /** 요청 파일을 읽지 못함(훅이 막 끝남) */
  missing: boolean;
  /** 인자를 읽을 수 없음 — [허용]을 보이지 않는다(거부·터미널만) */
  unreadable: boolean;
  /** 도구가 도는 작업 폴더(원문 전체 · 숨은 글자만 드러냄) */
  cwd: string;
  /** 하위 에이전트의 요청이면 그 종류·번호 */
  agent_type: string | null;
  agent_id: string | null;
  /** 하위 에이전트 요청의 요청자 줄 — 설명·깊이·띄운 요청(옛 앱은 칸 없음) */
  agent?: PromptAgentLine | null;
  /** 터미널 창이 함께 떠 있는 요청에서 세션이 지금 확인 대기가 아님 — 터미널에서 이미 답했을 수 있음(짐작) */
  terminal_maybe: boolean;
  /** 터미널 창이 함께 떠 있는 요청인데 대화 기록에서 이 요청의 도구 호출을 하나로 고르지 못함 — 터미널에서 답해도 카드가 저절로 닫히지 않을 수 있음 */
  terminal_untracked: boolean;
  /** "항상 허용" 선택지 — 설정 켬 · 등급 A·B · 읽힘 · 숨은 글자 없음 · Claude Code 가 제안을 줬을 때만(옛 앱은 칸 없음) */
  always?: PromptAlways | null;
  /** 끝난 요청을 "항상 허용"(제안 적용)으로 답했다 */
  always_applied?: boolean;
  /** 끝난 요청을 [허용하고 모드 바꾸기]로 답했으면 그 권한 모드(옛 앱은 칸 없음) */
  ctl_mode?: string | null;
}

/** 질문 도구 질문 하나의 답(Rust `prompt::AskAnswer`) — 질문·선택지는 번호로(화면 글은 숨은 글자를 드러낸 것이라 원문과 다르다) */
export interface AskAnswer {
  index: number;
  choice: number[];
  other: string | null;
}

/** 보낸 설문·선택 답과 전달 상태 */
export interface SentPrompt {
  turn_id: number | null;
  rid: string | null;
  at: string;
  /** 보낸 말 줄의 상태(delivering · confirm · delivered · handled · rejected). 줄이 지워졌으면 전달을 본 답은 delivered,
   * 아니면 gone(전달 기록 없음 — 카드가 편집 상태로 돌아간다) */
  state: string | null;
  note: string | null;
}

// ── 반드시 답해야 할 사항(src-tauri/src/must.rs) ─────────────────────

/** 열린 항목 하나 — 답이 세션에 전달되거나 [답하지 않겠습니다]를 고르기 전까지 남는다(저절로 닫히는 건 세션 끝·만료·터미널 선처리뿐) */
export interface MustItem {
  /** `p:<훅 요청 id>` · `t:<요청 id>` · `w:<요청 id>:<도구 단계>`(화면이 본 확인 창 — 그사이 바뀌면 닫기를 거절) */
  key: string;
  /** allow 허용 확인 · choice 질문 도구 · text 본문 물음(선택지·설문·자유 질문) · wait 터미널 확인 창 */
  kind: "allow" | "choice" | "text" | "wait";
  session_id: string;
  session_name: string;
  turn_id: number | null;
  seq: number | null;
  prompt_id: string | null;
  /** 기다리기 시작한 때 */
  since: string;
  summary: string;
  /** 세션의 마지막 요청인가 — 아니면 "이전 요청 #N 의 답 필요" */
  latest: boolean;
  /** 보낸 답이 전달을 기다린다 */
  sending: boolean;
  archived: boolean;
  live: boolean;
  /** 이 물음 뒤에 입력창·폰으로 그 세션에 말을 보낸 적이 있다(본문 물음만) — [답하지 않겠습니다]의 기본이 "알리지 않고 닫기" */
  replied?: boolean;
  /** 응답 끝(본문 물음 · 세션 화면에서만) */
  response?: string;
  /** 터미널 확인 창(wait)만 — 앱이 받지 못한 까닭(Rust `wait_cause`) */
  cause?: WaitCause;
  /** 터미널 확인 창(wait)만 — 하위 에이전트가 띄운 창이면 그 종류 */
  agent?: string;
  /** 터미널 확인 창(wait)만 — 앱이 받았다가 기다린 시간이 지나 넘긴 창이면 그 시간(초) */
  wait_s?: number;
}

/** 터미널 확인 창의 까닭 — cu_access Computer Use 앱 허용 창(훅이 불리지 않음) · plan 계획 승인 · ask_shape 앱이 받지 않는 질문 꼴 ·
 * no_hook 허용 확인 훅 없음 · expired 앱이 받았지만 기다린 시간이 지남 · passed 앱에서 터미널로 넘김 · no_request 훅이 있는데 요청이 오지 않음 · unknown 모름 */
/** 터미널 확인 창의 까닭(Rust `wait_cause`) — cu_access · peer_msg(다른 세션이 보낸 메시지 승인) · usage(사용량 동의) · dialog(그 밖의 대화 상자)는
 * 허용 확인 훅이 불리지 않아 앱·폰이 답할 수 없는 창이다(PC 화면에서 직접) */
export type WaitCause = "cu_access" | "peer_msg" | "usage" | "dialog" | "plan" | "ask_shape" | "no_hook" | "expired" | "passed" | "no_request" | "unknown";

/** 닫힌 까닭 — 카드에 남긴다 */
export interface MustClosed {
  turn_id: number | null;
  prompt_id: string | null;
  how: "answer" | "decline" | "quiet" | "clear" | "end" | "terminal";
  at: string | null;
  reason: string | null;
  note: string | null;
  /** 답하지 않기 알림 줄의 전달 상태 */
  delivery: string | null;
  next_seq: number | null;
  by: string | null;
}

export interface MustSession {
  items: MustItem[];
  closed: MustClosed[];
}

export interface ReplyRow {
  reply_id: string;
  session_id: string | null;
  session_name: string | null;
  card_title: string | null;
  kind: string | null;
  text: string | null;
  received_at: string;
  state: "confirm" | "delivering" | "delivered" | "handled" | "rejected";
  note: string | null;
  device: string | null;
  atts: string[];
}

/** 기기 단계(0.12.0): 보기만 < 답 보내기 < 예약까지 < 기록 관리까지 — 저장은 세 권한 열, 단계는 그 내림 */
export type DeviceLevel = "view" | "reply" | "schedule" | "manage";
/** 기기 종류 — PC 사람이 고른 값만 권한 판단에 쓴다(기기·서버가 알린 값은 힌트로 글만) */
export type DeviceKind = "phone" | "web" | "desktop" | "unknown";

export interface RelayDevice {
  pid: string;
  name: string;
  /** 실효 권한(접속 중 판단에 쓰는 값) — 계정 기기는 서버 상한·종류 확정·보류로 저장값보다 낮을 수 있다 */
  can_reply: boolean;
  /** 폰에서 세션 관리(보관함 보기·보관·고정·기록에서 지우기) */
  can_manage: boolean;
  /** 폰에서 예약 전송 만들기·고치기·취소·처리(기본 끔) */
  can_schedule: boolean;
  created_at: string;
  last_seen: string | null;
  /** 저장한 세 열(PC 에서 정한 값) */
  stored: { reply: boolean; schedule: boolean; manage: boolean };
  /** 저장한 단계(세 열의 내림) */
  level: DeviceLevel;
  /** 세 열이 단계로 딱 맞지 않는 옛 조합(예: 답 0·관리 1) */
  custom: boolean;
  eff_level: DeviceLevel;
  /** qr = PC 화면 QR·코드로 연결 · account = 코노티 계정 기기 */
  origin: "qr" | "account";
  kind: DeviceKind;
  kind_confirmed: boolean;
  /** 기기가 알린 종류(표시만 — 미리 고르지 않는다) */
  kind_hint: DeviceKind | null;
  can_approve: boolean;
  /** 0.14.0 전부터 기기 관리 권한이 있던 기기 — 넓어진 뜻을 아직 확인하지 않음 */
  approve_widened?: boolean;
  approve_active: boolean;
  approved_by: string | null;
  approved_by_name: string | null;
  /** 들인 기기의 상태: held(서버 보류) · removed(해제됨) */
  approver_state: "held" | "removed" | null;
  children: number;
  server_hold: boolean;
  hold_reason: string | null;
  hold_at: string | null;
  /** 마지막 경로 — 아직 값이 없으면 null(직접 연결 기능 전) */
  path: "relay" | "direct" | "lan" | null;
  /** 지금 연결된 경로(앱이 켜진 동안의 기록) — 연결돼 있지 않으면 null */
  live_path: "relay" | "direct" | "lan" | null;
  app: string | null;
  reply_requested_at: string | null;
  bypass_direct: boolean;
  expires_days: number | null;
}

/** 연결 요청의 사정(허용 창 표시용 — 힌트는 글로만) */
export interface PairContext {
  sas: string;
  origin: "qr" | "account";
  kind_hint_device: DeviceKind | null;
  kind_hint_server: DeviceKind | null;
  app: string | null;
  country: string | null;
  server_name: string | null;
  account_match: boolean | null;
  name_altered: boolean;
}

/** QR 기기 → 계정 기기 허용 대기 */
/** 계정 연결의 요금제·보안 알림(이벤트 `remote-notice`·`remote-security`) — 제목·본문·단추 이름은 Rust 가 정한다 */
export interface RemoteNotice {
  id?: string;
  kind: string;
  title: string;
  body: string;
  /** [단추 id, 이름] — keep · choose · later */
  actions: [string, string][];
  grace_until?: string | null;
}

/** 코노티 로그인의 refresh 저장 위치(Rust `account_login::store::StoreKind`) */
export type LoginStoreKind = "macos_keychain" | "windows_credential" | "file" | "memory";
/** 로그아웃 상태의 이유(Rust `account_login::OUT_REASONS`) */
export type LoginOutReason = "logged_out" | "logged_out_local" | "revoked" | "reused" | "expired";

/**
 * 코노티 계정 로그인 상태(0.13.0 — Rust `account_login::LoginState`, 이벤트 `login-state`). 토큰은 어떤 꼴로도 들어 있지 않다.
 * PC 연결(`RemoteStatus`, AI 작업 원격)과 별개다.
 */
export type LoginState =
  | { state: "signed_out"; reason: LoginOutReason | null }
  | { state: "signing_in"; silent: boolean; until_ms: number | null }
  | {
      state: "signed_in";
      /** 표시 이름 · 가린 이메일(예: ja***@example.com) */
      account: { name: string | null; email: string | null };
      plan: string | null;
      /** 지금 세션 토큰의 만료(자동 갱신) */
      expires: string | null;
      store_location: LoginStoreKind;
      /** 서버에 닿지 못해 갱신을 미루는 중 — 로그인은 유지 */
      offline: boolean;
      /** 서버(또는 앞단)가 갱신에 계약 밖 응답을 계속 준다 — 안내만, 로그인은 유지 */
      refresh_stuck: boolean;
      /** 로그인 계정이 PC 연결(AI 작업 원격)의 계정과 다르다 — 안내만 */
      link_mismatch: boolean;
    }
  | { state: "error"; code: string }
  | { state: "unavailable" };

/** 코노티 창 끝 화면의 이유(Rust `embed::END_REASONS`) */
export type EmbedEndReason = "logout" | "ended";

/**
 * 코노티 창(웹뷰 셸, 0.13.0 — Rust `embed::EmbedState`, 이벤트 `embed-state`). 토큰은 어떤 꼴로도 들어 있지 않다.
 * 코노티 로그인을 한 상태에서만 열 수 있다 — 문구는 src/loginText.ts 의 `EMBED`.
 * `unavailable` = 이 플랫폼에서는 코노티 창을 쓸 수 없다(Rust `embed::available()` — 지금은 macOS 만 · 문구 `EMBED.platformSoon`).
 */
export type EmbedState =
  | { state: "unavailable" }
  | { state: "closed" }
  | { state: "opening" }
  | { state: "open" }
  | { state: "ended"; reason: EmbedEndReason }
  | { state: "error"; code: string };

export interface RemoteStatus {
  linked: boolean;
  server: string | null;
  env_id: string | null;
  phase: string;
  text: string;
  linking: boolean;
  last_error: { code: string; text: string; details: unknown } | null;
  notice: RemoteNotice | null;
  clock_offset_s: number | null;
  keys_pinned: boolean;
  /** 이 컴퓨터 이름(등록할 때 보내는 값 — 표준화됨) */
  name: string;
  /** 지금 서버에 새 계정 연결을 시작할 수 있나(Rust `account_connect_available` — 운영 서버 준비 전에는 거짓) — 거짓이면 연결 단추를 막고 안내만 */
  can_link: boolean;
}

/** 기기별 연결 경로(`relay_paths` — 앱이 켜진 동안의 기록) */
export interface PathInfo {
  pid: string;
  path: "direct" | "lan" | "relay" | "offline";
  since: string;
  last_path: string | null;
  last_direct_at: string | null;
  /** 서버 경유 중 첨부를 텍스트 전용으로 거절한 마지막 때·횟수·종류(att 올리기 · att_get 보기) */
  blocked_at: string | null;
  blocked_n: number;
  blocked_m: "att" | "att_get" | null;
}

/** 원격 승인(방법 C) 대기 — 기기 관리 권한 기기가 들이는 중인 새 기기 */
export interface BoundOffer {
  id: string;
  name: string;
  kind_hint: DeviceKind | null;
  want_reply: boolean;
  by_name: string | null;
  expires_in: number;
}

export interface RemoteActionResult {
  ok: boolean;
  text: string;
  open_url: string | null;
}

export interface ClaimView {
  pid: string;
  name: string;
  prefill: DeviceLevel;
  cap: DeviceLevel;
  kind_hint: DeviceKind | null;
  country: string | null;
  drops_flags: boolean;
  waited_sec: number;
}

export interface RelayStatus {
  enabled: boolean;
  env: "prod" | "dev";
  host: string;
  status: { state: "off" | "connecting" | "online" | "error" | "upgrade"; error: string | null; since: string | null; phones_online: number };
  devices: RelayDevice[];
  offer: RelayOffer | null;
  pending: { name: string; sas: string; waited_sec: number; ctx: PairContext | null } | null;
  claim: ClaimView | null;
  /** 허용 창을 한 시간에 10번 넘게 열어 한 시간 동안 자동 거절 중 */
  windows_blocked: boolean;
  /** 이 PC 가 코노티 계정에 등록됐나 */
  account_env: boolean;
  /** 원격 승인(방법 C) 대기 — PC 전체 3개까지 */
  bound: BoundOffer[];
  remote: {
    account: boolean;
    link: boolean;
    p2p: boolean;
    p2p_build: boolean;
    notify: string | null;
    qr_perm_confirm: boolean;
    /** 지금 중계 연결이 이 PC 의 환경으로 묶였나(안내용) */
    env_bound: boolean;
    /** 서버가 직접 연결을 막지 않았나(안내용) */
    p2p_server: boolean;
  };
  push: boolean;
  paused: boolean;
  confirm: boolean;
  bg_resume: boolean;
  /** 음성 대화 받아쓰기 받기 · 끝난 대화를 다음 요청에 자동으로 붙이기 · 저장된 음성 대화 수(0.13.0) */
  voice: boolean;
  voice_auto: boolean;
  voice_notes: number;
  pending_confirm: number;
  replies: ReplyRow[];
  mcp_add_command: string;
  /** 채널 등록이 사라진 실행 파일을 가리킨다(앱 폴더 이름·설치 폴더가 바뀜) — 다시 등록할 명령 */
  channel_stale: { registered: string; fix_command: string } | null;
  start_command: string;
}

export interface RelayOffer {
  uri: string;
  /** Rust 가 만든 QR SVG (외부 라이브러리 없음) */
  svg: string;
  expires_in: number;
  /** 계정에 등록한 PC 의 12자 코드("ABCD-EFGH-JKMN") — 단독 PC 는 null */
  code: string | null;
  /** 이 제안에 들어온 실패한 시도 수 */
  attempts: number;
}

export interface Available {
  version: string;
  notes: string | null;
  date: string | null;
}

export interface UpdateState {
  current: string;
  /** 업데이트된 뒤 처음 열었으면 그 버전의 바뀐 점(마크다운) */
  whats_new: string | null;
  check: boolean;
  skipped: string | null;
  available: Available | null;
  /** 디스크에 설치된 더 새 버전 — 다시 시작하면 적용 */
  installed: string | null;
  last_check: string | null;
  last_error: string | null;
}

/** 알림 줄의 버튼(되돌리기 등) — 있으면 알림이 조금 더 오래 남는다 */
export interface ToastAction {
  label: string;
  run: () => void | Promise<void>;
}
export type ToastFn = (msg: string, action?: ToastAction) => void;

/** 여러 요청의 읽음이 한꺼번에 바뀌었다(모두 읽음 · 되돌리기) — 열려 있는 대화가 받아 둔 요청에 바로 반영한다.
 *  `at` 이 null 이면 안 읽음으로 되돌린 것 */
export const READ_EVENT = "inbox-read";
export function announceRead(ids: number[], at: string | null) {
  window.dispatchEvent(new CustomEvent(READ_EVENT, { detail: { ids, at } }));
}

/** 한꺼번에 읽음으로 바꾼 요청들과 그 시각 — 되돌리기용 */
export interface ReadBatch {
  ids: number[];
  at: string;
}

/** 세션 안 요청 목차 한 줄 */
export interface OutlineRow {
  id: number;
  seq: number;
  prompt_at: string;
  /** 요청 본문 앞부분(첨부 경로 목록을 뗀 것) */
  head: string;
  slash_command: string | null;
  origin: string | null;
  peer_name: string | null;
  status: Status;
  needs_input: boolean;
  unread: boolean;
  summary: string | null;
  atts: number;
  tags: TurnTag[];
}

export type RelayKey =
  | "enabled"
  | "env"
  | "push"
  | "paused"
  | "confirm"
  | "bg_resume"
  // 0.12.0 환경 쪽 스위치 — 계정 기기 접속 · 원격으로 새 기기 들이기 · 직접 연결 · 원격 활동 알림("" = 기본) · QR 기기 전권 세션 PC 확인
  | "account"
  | "link"
  | "p2p"
  | "notify"
  | "qr_perm_confirm"
  // 0.13.0 음성 대화 받아쓰기 — 받기 · 끝난 대화를 다음 요청에 자동으로 붙이기(둘 다 기본 켬)
  | "voice"
  | "voice_auto";

export type Filter = "all" | "unread" | "attention" | "active" | "history";

export { REPLY_HEADER, LEGACY_REPLY_HEADER, phoneReply } from "./headers";

export type QuotePart = "prompt" | "response";

/** 메신저식 답장 — 보낸 말 본문 맨 앞의 `답장: #12 결과 「발췌」` 한 줄(Rust text::quote_line 과 같아야 한다) */
export interface Quote {
  seq: number;
  part: QuotePart;
  text: string;
}

/** 입력창이 들고 있는 답장 대상 */
export interface QuoteTarget extends Quote {
  turn: number;
}

const QUOTE_RE = /^답장: #(\d+) (요청|결과) 「(.*)」$/;

/** 본문 맨 앞의 답장 줄을 풀어 (답장 대상, 나머지 본문) */
export function splitQuote(body: string): { quote: Quote | null; rest: string } {
  const s = body.replace(/^[\r\n]+/, "");
  const nl = s.indexOf("\n");
  const first = (nl < 0 ? s : s.slice(0, nl)).trimEnd();
  const m = first.match(QUOTE_RE);
  if (!m) return { quote: null, rest: body };
  const rest = nl < 0 ? "" : s.slice(nl + 1).replace(/^[\r\n]+/, "");
  return { quote: { seq: Number(m[1]), part: m[2] === "결과" ? "response" : "prompt", text: m[3] }, rest };
}

/** 답장 미리보기에 쓸 한 줄 — 요청 본문(머리말·앞 답장 줄을 뗀 것) 또는 결과 */
export function quoteExcerpt(t: Turn, part: QuotePart): string {
  const src = part === "response" ? (t.response_text || t.summary || t.understanding || "") : splitQuote(phoneReply(t.prompt_text)?.body ?? t.prompt_text ?? "").rest;
  const flat = src.split("\n").map((l) => l.trim()).filter(Boolean).join(" ").replace(/\*\*/g, "").replace(/`/g, "");
  const max = part === "response" ? 240 : 160;
  return flat.length > max ? `${flat.slice(0, max)}…` : flat;
}

export const quoteLabel = (q: { seq: number; part: QuotePart }) => `#${q.seq} ${q.part === "response" ? "결과" : "요청"}`;

/** 구독 사용량 창 하나(0.13.0 — Rust `usage::WinView`, 폰 `usage_get` 과 같은 모양) */
export interface UsageWin {
  /** 사용률(%) 0~100 */
  used: number;
  /** 초기화 시각(UTC ISO) — 모르면 null */
  resets_at: string | null;
  /** 관측 시각(UTC ISO) — "N분 전 기준" */
  at: string;
  /** 초기화 시각이 지났다(새 값은 다음 사용 때) */
  reset: boolean;
  /** 창 길이(분) — 300 · 10080 */
  minutes: number;
}

export interface UsageTool {
  tool: "claude" | "codex";
  /** 값을 읽은 곳 — 없으면 null */
  src: "statusline" | "usage_cache" | "rollout" | null;
  plan: string | null;
  five_hour: UsageWin | null;
  weekly: UsageWin | null;
}

export interface UsageView {
  now: string;
  tools: UsageTool[];
}

export interface UsageLocal {
  show: boolean;
  phone: boolean;
  /** 표시가 꺼져 있으면 null(파일을 읽지 않았다) */
  view: UsageView | null;
  /** 상태줄 스크립트에 이을 한 줄 */
  tap_line: string;
}

export const api = {
  listSessions: (filter: Filter, query: string) => invoke<SessionItem[]>("list_sessions", { filter, query }),
  getChat: (sessionId: string, beforeSeq?: number, limit?: number) =>
    invoke<ChatPage>("get_chat", { sessionId, beforeSeq: beforeSeq ?? null, limit: limit ?? null }),
  getTurn: (turnId: number) => invoke<TurnDetail>("get_turn", { turnId }),
  /** 요청별 변경 보기 — 대화 기록을 다시 읽어 편집 도구 입력을 모은다(기록 기준 · 저장 안 함) */
  turnEdits: (turnId: number) => invoke<TurnEdits>("turn_edits", { turnId }),
  markRead: (turnIds: number[]) => invoke<void>("mark_read", { turnIds }),
  markUnread: (turnId: number) => invoke<void>("mark_unread", { turnId }),
  /** 세션 하나(없으면 모든 세션)의 안 읽은 결과를 모두 읽음으로 — 되돌리기에 넘길 묶음을 돌려준다 */
  markSessionRead: (sessionId: string | null) => invoke<ReadBatch>("mark_session_read", { sessionId }),
  restoreUnread: (b: ReadBatch) => invoke<number>("restore_unread", { ids: b.ids, at: b.at }),
  sessionOutline: (sessionId: string) => invoke<OutlineRow[]>("session_outline", { sessionId }),
  setStarred: (turnId: number, starred: boolean) => invoke<void>("set_starred", { turnId, starred }),
  setPinned: (sessionId: string, pinned: boolean) => invoke<void>("set_pinned", { sessionId, pinned }),
  setHidden: (sessionId: string, hidden: boolean) => invoke<void>("set_hidden", { sessionId, hidden }),
  counts: () => invoke<Counts>("get_counts"),
  hookStatus: () => invoke<HookStatus>("hook_status"),
  installHooks: () => invoke<HookStatus>("install_hooks"),
  /** 허용 확인 훅 자동 맞추기 — 안내 띠를 보일까(우리 훅을 설치해 둔 사람에게서 permit 이 빠졌거나 옛 꼴 ∧ 아직 묻지 않음) */
  permitOffer: () => invoke<PermitOffer>("permit_offer"),
  /** 안내 띠의 답 — 켜면 지금 permit 한 줄을 맞추고 앞으로 앱이 켜질 때도 맞춘다. 끄면 다시 묻지 않는다(어느 쪽이든 알림은 사라진다) */
  permitConsent: (yes: boolean) => invoke<HookStatus>("permit_consent", { yes }),
  /** CLI 설정 따르기 — 지금 값 · 선택지 · CLI 설정 파일의 값 */
  cliPrefsGet: () => invoke<CliPrefsView>("cli_prefs_get"),
  /** 덮어쓰기 칸 저장(빈 값 = 덮어쓰지 않음) — 따르기 켜기·끄기는 `setSetting("cli_follow", 0|1)` */
  cliPrefsSet: (key: string, value: string) => invoke<CliPrefs>("cli_prefs_set", { key, value }),
  uninstallHooks: () => invoke<HookStatus>("uninstall_hooks"),
  appInfo: () => invoke<AppInfo>("app_info"),
  about: () => invoke<About>("about"),
  setSetting: (key: string, value: number) => invoke<void>("set_setting", { key, value }),
  /** 업그레이드 때 만든 백업 사본(데이터 폴더의 DB 사본) — 수·바이트. 지우기는 사용자가 누를 때만(자동 삭제 없음) */
  backupCopies: () => invoke<{ count: number; bytes: number }>("backup_copies"),
  backupCopiesDelete: () => invoke<{ count: number; bytes: number }>("backup_copies_delete"),
  rescan: () => invoke<void>("rescan"),
  /** 오프라인 스위치(환경변수 AI_INBOX_OFFLINE)가 켜져 있나 — 읽기만 */
  netOffline: () => invoke<boolean>("net_offline"),
  relayStatus: () => invoke<RelayStatus>("relay_status"),
  relaySet: (key: RelayKey, value: string) => invoke<void>("relay_set", { key, value }),
  relayNewOffer: () => invoke<RelayOffer>("relay_new_offer"),
  relayCancelOffer: () => invoke<void>("relay_cancel_offer"),
  relayCancelBound: (id: string) => invoke<void>("relay_cancel_bound", { id }),
  relayPaths: () => invoke<PathInfo[]>("relay_paths"),
  /** 보여 준 확인 코드(sas)와 함께 — 그사이 요청이 바뀌었으면 거부된다 */
  /** 허용 창의 결정 — 허용하려면 사람이 종류를 골라야 한다(미리 선택 없음), 단계는 기본 보기만 */
  relayDecidePair: (approve: boolean, sas: string, level: DeviceLevel, kind: DeviceKind | null) =>
    invoke<void>("relay_decide_pair", { approve, sas, level, kind }),
  /** 해제 — cascade: 이 기기가 원격으로 들인 기기도 함께(기본 예). 지운 기기 pid 목록 */
  relayRemoveDevice: (pid: string, cascade = true) => invoke<string[]>("relay_remove_device", { pid, cascade }),
  relaySetDeviceLevel: (pid: string, level: DeviceLevel, kind: DeviceKind | null = null) =>
    invoke<void>("relay_set_device_level", { pid, level, kind }),
  relayConfirmKind: (pid: string, kind: DeviceKind) => invoke<void>("relay_confirm_kind", { pid, kind }),
  /** 기기 관리 권한 — 주기는 화면이 두 번 확인(경고)한 뒤 confirmed=true */
  relaySetDeviceApprove: (pid: string, on: boolean, confirmed: boolean) => invoke<void>("relay_set_device_approve", { pid, on, confirmed }),
  relaySetDeviceBypass: (pid: string, on: boolean) => invoke<void>("relay_set_device_bypass", { pid, on }),
  relayClearHold: (pid: string) => invoke<void>("relay_clear_hold", { pid }),
  relayDecideReplyRequest: (pid: string, approve: boolean, kind: DeviceKind | null = null) =>
    invoke<void>("relay_decide_reply_request", { pid, approve, kind }),
  relayDecideClaim: (pid: string, approve: boolean, level: DeviceLevel, kind: DeviceKind | null) =>
    invoke<void>("relay_decide_claim", { pid, approve, level, kind }),
  // 코노티 계정 연결(0.12.0 — docs/REMOTE.md). 화면 문구는 Rust(relay/remote_text.rs)가 준다
  remoteAccountStatus: () => invoke<RemoteStatus>("remote_account_status"),
  remoteLinkStart: () => invoke<RemoteStatus>("remote_link_start"),
  remoteLinkCancel: () => invoke<void>("remote_link_cancel"),
  remoteUnlink: () => invoke<string>("remote_unlink"),
  remoteNoticeAction: (action: string) => invoke<RemoteActionResult>("remote_notice_action", { action }),
  remoteEnrollDecide: (approve: boolean) => invoke<string>("remote_enroll_decide", { approve }),
  // 코노티 계정 로그인(0.13.0 — 공지·알림 등 코노티 기능용, PC 연결과 별개). 문구는 src/loginText.ts
  loginState: () => invoke<LoginState>("login_state"),
  loginStart: () => invoke<LoginState>("login_start"),
  loginCancel: () => invoke<LoginState>("login_cancel"),
  logout: () => invoke<LoginState>("logout"),
  loginRefreshNow: () => invoke<LoginState>("login_refresh_now"),
  // 코노티 창(웹뷰 셸 — 코노티 웹 앱을 로그인 상태로 별도 창에서). 로그인한 상태에서만
  embedState: () => invoke<EmbedState>("embed_state"),
  embedOpen: () => invoke<EmbedState>("embed_open"),
  embedClose: () => invoke<EmbedState>("embed_close"),
  relaySetDeviceReply: (pid: string, canReply: boolean) => invoke<void>("relay_set_device_reply", { pid, canReply }),
  relaySetDeviceSchedule: (pid: string, canSchedule: boolean) => invoke<void>("relay_set_device_schedule", { pid, canSchedule }),
  relaySetDeviceManage: (pid: string, canManage: boolean) => invoke<void>("relay_set_device_manage", { pid, canManage }),
  relayAckApproveWiden: () => invoke<void>("relay_ack_approve_widen"),
  conotiSetSessionMode: (sessionId: string, mode: number) => invoke<void>("conoti_set_session_mode", { sessionId, mode }),
  conotiDecide: (replyId: string, approve: boolean) => invoke<void>("conoti_decide", { replyId, approve }),
  conotiPending: (sessionId: string) => invoke<ReplyRow[]>("conoti_pending", { sessionId }),
  sendMessage: (sessionId: string, text: string, atts: string[] = [], quote?: QuoteTarget | null) =>
    invoke<OutboxItem>("send_message", { sessionId, text, atts, quoteTurn: quote?.turn ?? null, quotePart: quote?.part ?? null }),
  sessionOutbox: (sessionId: string) => invoke<OutboxItem[]>("session_outbox", { sessionId }),
  /** 폰에서 받은 음성 대화 받아쓰기(이 세션 — 시작 시각 순, 턴은 펼칠 때 voiceTurns) */
  voiceNotes: (sessionId: string) => invoke<VoiceNote[]>("voice_notes", { sessionId }),
  voiceTurns: (noteId: number, from: number, limit?: number) => invoke<VoiceTurnsPage>("voice_turns", { noteId, from, limit }),
  /** 카드의 [다음 요청에 붙이기 / 붙이지 않기] */
  voiceSetRef: (noteId: number, on: boolean) => invoke<void>("voice_set_ref", { noteId, on }),
  /** 입력창 위 [빼기] — 이 세션의 다음 요청에 붙을 음성 대화를 붙이지 않음으로 */
  voiceSkipSession: (sessionId: string) => invoke<number>("voice_skip_session", { sessionId }),
  voiceDelete: (ids: number[]) => invoke<number>("voice_delete", { ids }),
  /** 설정의 [저장된 음성 대화 모두 지우기] */
  voiceClearAll: () => invoke<number>("voice_clear_all"),
  voiceSummary: () => invoke<{ notes: number; turns: number }>("voice_summary"),
  // 구독 사용량(0.13.0 — usage.rs): 이 PC 의 파일에서 읽은 숫자만
  usageLocal: () => invoke<UsageLocal>("usage_local"),
  cancelMessage: (replyId: string) => invoke<void>("cancel_message", { replyId }),
  recentDirs: () => invoke<string[]>("recent_dirs"),
  pickFolder: () => invoke<string | null>("pick_folder"),
  /** `ctl` = 새 작업에서 고른 모드·모델·effort(빈 칸 = 설정 그대로 — 세션 제어 `session_ctl.rs`) */
  startTask: (cwd: string, text: string, atts: string[] = [], agent: Agent = "claude", ctl: CtlPick | null = null) =>
    invoke<{ short_id: string; session_id: string | null }>("start_task", { cwd, text, atts, agent, ctl }),
  /** 세션 설정 — 지금 값 · 이 앱의 덮어쓰기 · 고를 수 있는 값 · 적용 시점(`session_ctl.rs`) */
  sessionCtlGet: (sessionId: string) => invoke<CtlView>("session_ctl_get", { sessionId }),
  /** `value` null = 덮어쓰기 지움(CLI 설정을 따름) */
  sessionCtlSet: (sessionId: string, field: CtlField, value: string | null) => invoke<CtlView>("session_ctl_set", { sessionId, field, value }),
  /** PC 설정 "IDE 확장" — 이 PC 의 VS Code 계열 IDE 와 확장 설치·연결 상태(Rust `session_ide::ide_ext_list`) */
  ideExtList: () => invoke<IdeExtRow[]>("ide_ext_list"),
  /** 사용자가 누른 IDE 에 확장 넣기(`<IDE CLI> --install-extension` — 수십 초) — 성공 글 · 실패는 오류 글 */
  ideExtInstall: (id: string) => invoke<string>("ide_ext_install", { id }),
  codexStatus: () => invoke<CodexStatus>("codex_status"),
  /** 이미지 원본 바이트를 그대로 넘긴다(base64 로 부풀리지 않게) */
  attachmentPut: (bytes: Uint8Array, name: string) =>
    invoke<AttMeta>("attachment_put", bytes, { headers: { "x-name": encodeURIComponent(name.slice(0, 120)) } }),
  attachmentGet: (id: string, size: AttSize) => invoke<ArrayBuffer>("attachment_get", { id, size }),
  attachmentMeta: (ids: string[]) => invoke<AttMeta[]>("attachment_meta", { ids }),
  attachmentReveal: (id: string) => invoke<void>("attachment_reveal", { id }),
  archiveTurns: (query: string, before: string | null, tags?: TagFilter) =>
    invoke<Page<TurnHit>>("archive_turns", { query, before, limit: 40, tags: tags && filterActive(tags) ? tags : null }),
  archiveMessages: (query: string, device: "all" | "desktop" | "phone", imagesOnly: boolean, before: string | null) =>
    invoke<Page<SentMessage>>("archive_messages", { query, device, imagesOnly, before, limit: 60 }),
  archiveImages: (query: string, before: string | null) => invoke<Page<ArchiveImage>>("archive_images", { query, before, limit: 120 }),
  archiveStats: () => invoke<ArchiveStats>("archive_stats"),
  archiveDeleteMessages: (rids: string[]) => invoke<number>("archive_delete_messages", { rids }),
  archiveDeleteImages: (ids: string[]) => invoke<number>("archive_delete_images", { ids }),
  archiveSessions: (query: string, scope: SessionScope, short: boolean, idleDays: number | null, offset: number) =>
    invoke<Page<SessionRow>>("archive_sessions", { query, scope, short, idleDays, offset }),
  archiveSetArchived: (ids: string[], archived: boolean) => invoke<number>("archive_set_archived", { ids, archived }),
  archiveTidy: (kind: "short" | "idle") => invoke<number>("archive_tidy", { kind }),
  // 세션 정리(0.13.0) — 규칙 분석(모델 호출 없음) · 보관만 · 마지막 묶음 되돌리기(7일)
  sessionTidyAnalyze: () => invoke<TidyAnalysis>("session_tidy_analyze"),
  sessionTidyApply: (ids: string[]) => invoke<TidyApplied>("session_tidy_apply", { ids }),
  sessionTidyUndo: () => invoke<{ restored: number; result: "ok" | "nothing" | "expired" }>("session_tidy_undo"),
  sessionTidyStatus: (refresh = false) => invoke<TidyStatus>("session_tidy_status", { refresh }),
  /** 세션 명령 — 대화 압축·비우기의 가능 여부·상태와 입력창 `/` 목록(설치된 스킬 이름·설명) */
  slashList: (sid: string) => invoke<SlashView>("slash_list", { sid }),
  /** 대화 압축·비우기 시작(바로 돌아오고 끝나면 `slash-changed`) — 비우기는 확인 창을 거쳐 `confirmed: true` 로만 */
  slashRun: (sid: string, cmd: SlashCmd, confirmed: boolean) => invoke<void>("slash_run", { sid, cmd, confirmed }),
  /** 지운 세션 id 와, 진행 중이거나 전달 대기 말이 있어 남긴 세션 이름 */
  archiveDeleteSessions: (ids: string[]) => invoke<{ deleted: string[]; skipped: string[] }>("archive_delete_sessions", { ids }),
  /** /clear 로 끝난 대화의 처리: keep(이력으로 보관) · purge(삭제 예약) · ask(보류) */
  clearDecide: (ids: string[], decision: EndedState) => invoke<number>("clear_decide", { ids, decision }),
  /** onlyUndecided: 아직 안내를 확인하지 않은 것만 · 아니면 삭제 예약·미정 전체 */
  clearList: (onlyUndecided: boolean) => invoke<ClearRow[]>("clear_list", { onlyUndecided }),
  /** 기본 처리를 그대로 두고 안내만 확인 */
  clearAck: (ids: string[]) => invoke<void>("clear_ack", { ids }),
  clearOverview: () => invoke<ClearOverview>("clear_overview"),
  historyStatus: () => invoke<HistoryStatus>("history_status"),
  /** 응답 요약(가벼운 모델, 선택 기능) — 켜기·하루 사용량·쓸 모델 */
  digestStatus: () => invoke<DigestStatus>("digest_status"),
  /** 켜기(= 동의) · 끄기. 켠 뒤에 끝난 응답만 요약한다 */
  digestSet: (on: boolean) => invoke<void>("digest_set", { on }),
  /** 저장된 모델 요약 지우기(turn.digest 만 비운다 — 응답 원문·규칙 요약은 그대로). 지운 수 */
  digestClear: () => invoke<number>("digest_clear"),
  /** 응답 요약의 하루 호출 상한 — "" 기본값으로 · "unlimited" 제한 없음 · "1"~"5000" (이 PC 화면 전용 — 폰 rpc 에는 없다) */
  digestSetCap: (value: string) => invoke<void>("digest_set_cap", { value }),
  /** daily_cap: 이력 검색·태그 제안의 하루 호출 상한("" 기본값으로 · "unlimited" · "1"~"5000") */
  historySet: (key: "enabled" | "consent" | "provider" | "model_claude" | "model_codex" | "daily_cap", value: string) => invoke<void>("history_set", { key, value }),
  historyDetect: () => invoke<LlmDetection>("history_detect"),
  /** 빈 문자열이면 지운다. 값은 다시 돌려받지 못한다 */
  historyForgetKey: () => invoke<void>("history_forget_key"),
  schedAdd: (n: SchedNew) => invoke<SchedItem>("sched_add", { new: n }),
  schedList: (sessionId?: string) => invoke<SchedItem[]>("sched_list", { sessionId: sessionId ?? null }),
  schedCounts: () => invoke<{ active: number; held: number }>("sched_counts"),
  schedUpdate: (id: string, edit: SchedEdit) => invoke<SchedItem>("sched_update", { id, edit }),
  schedCancel: (id: string) => invoke<void>("sched_cancel", { id }),
  schedAct: (id: string, op: "send" | "drop") => invoke<void>("sched_act", { id, op }),
  schedSettings: () => invoke<SchedSettings>("sched_settings"),
  schedSetSetting: (key: "paused" | "busy_default" | "perm", value: string) => invoke<void>("sched_set_setting", { key, value }),
  schedPermInfo: (sessionId: string) => invoke<PermInfo>("sched_perm_info", { sessionId }),
  schedWarnOff: (sessionId: string, off: boolean) => invoke<void>("sched_warn_off", { sessionId, off }),
  schedAllowSet: (sessionId: string, on: boolean) => invoke<void>("sched_allow_set", { sessionId, on }),
  schedWindowSave: (w: { id: number | null; name: string; days: number; start: string; end: string; tz: string; enabled: boolean }) => invoke<number>("sched_window_save", w),
  schedWindowDelete: (id: number) => invoke<void>("sched_window_delete", { id }),
  schedRuleSet: (scope: "session" | "tag", key: string, action: SchedPolicy | "") => invoke<void>("sched_rule_set", { scope, key, action }),
  historyAsk: (messages: HistoryMsg[], localOnly = false, tags?: TagFilter) =>
    invoke<HistoryAnswer>("history_ask", { messages, localOnly, tags: tags && filterActive(tags) ? tags : null }),
  // ── 요청 태그 ──
  getChatTagged: (sessionId: string, filter: TagFilter, beforeSeq?: number, limit?: number) =>
    invoke<ChatPage>("get_chat_tagged", { sessionId, filter, beforeSeq: beforeSeq ?? null, limit: limit ?? null }),
  tagOverview: () => invoke<TagOverview>("tag_overview"),
  tagSession: (sessionId: string) => invoke<SessionTags>("tag_session", { sessionId }),
  tagCreate: (name: string, color = "", minor = false) => invoke<number>("tag_create", { name, color, minor }),
  tagUpdate: (id: number, patch: { name?: string; color?: string; minor?: boolean }) =>
    invoke<void>("tag_update", { id, name: patch.name ?? null, color: patch.color ?? null, minor: patch.minor ?? null }),
  tagMerge: (from: number, to: number) => invoke<void>("tag_merge", { from, to }),
  tagDelete: (id: number) => invoke<void>("tag_delete", { id }),
  tagRuleAdd: (tagId: number, kind: "path" | "keyword", pattern: string, suggested = false) =>
    invoke<number>("tag_rule_add", { tagId, kind, pattern, suggested }),
  tagRuleRemove: (id: number) => invoke<void>("tag_rule_remove", { id }),
  tagResetDefaults: () => invoke<number>("tag_reset_defaults"),
  turnTagSet: (turnIds: number[], tagId: number, on: boolean) => invoke<void>("turn_tag_set", { turnIds, tagId, on }),
  tagSuggestFolders: () => invoke<FolderSuggestion[]>("tag_suggest_folders"),
  tagSuggestForTurn: (turnId: number, tagId: number) => invoke<RuleCandidate[]>("tag_suggest_for_turn", { turnId, tagId }),
  tagContext: (sessionId: string, filter: TagFilter, label: string) => invoke<string>("tag_context", { sessionId, filter, label }),
  tagAiStatus: () => invoke<TagAiStatus>("tag_ai_status"),
  tagAiSet: (key: "enabled" | "consent", value: string) => invoke<void>("tag_ai_set", { key, value }),
  tagAiSuggest: () => invoke<{ asked: number; suggested: number }>("tag_ai_suggest"),
  tagAiPending: (limit?: number) => invoke<TagAiPending[]>("tag_ai_pending", { limit: limit ?? null }),
  tagAiDecide: (turnId: number, tagId: number, accept: boolean) => invoke<void>("tag_ai_decide", { turnId, tagId, accept }),
  tagAiDecideAll: (accept: boolean) => invoke<number>("tag_ai_decide_all", { accept }),
  updateState: () => invoke<UpdateState>("update_state"),
  updateAck: () => invoke<void>("update_ack"),
  /** 앱 안 창(설정·폰 연결 등)이 메인 화면을 가리는가 — 가린 동안은 앱을 보고 있어도 OS 알림을 띄운다(카드가 보이지 않는다) */
  uiCovered: (covered: boolean) => invoke<void>("ui_covered", { covered }),
  updateSetCheck: (on: boolean) => invoke<void>("update_set_check", { on }),
  updateSkip: (version: string) => invoke<void>("update_skip", { version }),
  updateCheckNow: () => invoke<Available | null>("update_check_now"),
  updateInstall: () => invoke<void>("update_install"),
  appRestart: () => invoke<void>("app_restart"),
  promptList: () => invoke<PromptItem[]>("prompt_list"),
  imageJobs: () => invoke<ImageJob[]>("image_jobs"),
  imageDecide: (id: string, approve: boolean) => invoke<void>("image_decide", { id, approve }),
  imageResend: (id: string) => invoke<void>("image_resend", { id }),
  imageDismiss: (id: string) => invoke<void>("image_dismiss", { id }),
  imageSettings: () => invoke<ImageInstall>("image_settings"),
  imageSetEnabled: (on: boolean) => invoke<ImageInstall>("image_set_enabled", { on }),
  skillPackList: () => invoke<SkillCard[]>("skill_pack_list"),
  skillPackApply: (name: string) => invoke<SkillPackReply>("skill_pack_apply", { name }),
  skillPackRemove: (name: string) => invoke<SkillPackReply>("skill_pack_remove", { name }),
  /** 항상 허용 — 켜기는 메인 창에서만(확인 문구를 Rust 가 다시 대조), 끄기는 언제나 */
  imageAutoStatus: () => invoke<AutoStatus>("image_auto_status"),
  imageAutoWarning: (all: boolean, cap: number, span: string, unlimited: boolean, rateOff: boolean, extra?: LooseExtra) =>
    invoke<AutoWarning>("image_auto_warning", { all, cap, span, unlimited, rateOff, extra: extra ?? null }),
  imageAutoSessions: () => invoke<AutoSessionPick[]>("image_auto_sessions"),
  imageAutoEnable: (req: AutoEnableReq) => invoke<AutoStatus>("image_auto_enable", { req }),
  imageAutoDisable: () => invoke<AutoStatus>("image_auto_disable"),
  imageAutoReveal: (id: string) => invoke<void>("image_auto_reveal", { id }),
  /** 작업 위임(Claude ↔ Codex) — 허용 창 · 결과 다시 보내기 · 설정 · 분담 추천 */
  delegateJobs: () => invoke<DelegateJob[]>("delegate_jobs"),
  delegateDecide: (id: string, approve: boolean) => invoke<void>("delegate_decide", { id, approve }),
  delegateResend: (id: string) => invoke<void>("delegate_resend", { id }),
  delegateDismiss: (id: string) => invoke<void>("delegate_dismiss", { id }),
  delegateSettings: () => invoke<DelegateSettings>("delegate_settings"),
  delegateSet: (which: "claude" | "codex" | "auto_pick" | "codex_notify", on: boolean) => invoke<DelegateSettings>("delegate_set", { which, on }),
  delegateRecommend: (kind: string, caller: "claude" | "codex") => invoke<DelegateRec>("delegate_recommend", { kind, caller }),
  delegateReveal: (id: string) => invoke<void>("delegate_reveal", { id }),
  /** 작업 항상 허용 — 켜기는 메인 창에서만(확인 문구를 Rust 가 다시 대조), 끄기는 언제나 */
  delegateAutoStatus: () => invoke<DelegateAutoStatus>("delegate_auto_status"),
  delegateAutoWarning: (all: boolean, cap: number, files: boolean, span: string, unlimited: boolean, rateOff: boolean, extra?: LooseExtra) =>
    invoke<DelegateAutoWarning>("delegate_auto_warning", { all, cap, files, span, unlimited, rateOff, extra: extra ?? null }),
  /** 제한 풀기 바꾸기(메인 창에서만) — feature: image · task */
  allowLimitsSet: (feature: "image" | "task", limits: Limits) => invoke<Limits>("allow_limits_set", { feature, limits }),
  /** [모두 제한 없음] — 제한 풀기 전부 · 켜져 있으면 그 항상 허용의 옵션도(범위는 그대로) · 다음 켜기 창 값 */
  allowPresetAll: (feature: "image" | "task") => invoke<Limits>("allow_preset_all", { feature }),
  /** 복원 거절·저장 실패 안내 닫기 */
  allowNoteClear: () => invoke<void>("allow_note_clear"),
  delegateAutoEnable: (req: DelegateEnableReq) => invoke<DelegateAutoStatus>("delegate_auto_enable", { req }),
  delegateAutoDisable: () => invoke<DelegateAutoStatus>("delegate_auto_disable"),
  /** `always` = "항상 허용"으로 답할 때 카드가 보인 선택지의 digest(`PromptAlways.digest`) — 허용에만. 규칙 글은 보내지 않는다(훅이 자기가 받은 제안을 그대로 낸다) */
  promptAnswer: (id: string, digest: string, decision: "allow" | "deny" | "pass", answers?: AskAnswer[], always?: string) =>
    invoke<string>("prompt_answer", { id, digest, decision, answers: answers ?? null, always: always ?? null, mode: null }),
  /** [허용하고 모드 바꾸기] — 허용하면서 그 세션의 권한 모드를 `mode` 로(즉시 · 훅이 setMode 를 짓는다). 이름 하나만 보낸다 */
  promptAllowWithMode: (id: string, digest: string, mode: string) =>
    invoke<string>("prompt_answer", { id, digest, decision: "allow", answers: null, always: null, mode }),
  /** "항상 허용" 폰별 범위(설정 화면) — 기기 관리 권한이 있는 폰만 고를 수 있다 */
  promptAlwaysPhones: () => invoke<PromptAlwaysPhone[]>("prompt_always_phones"),
  promptAlwaysPhoneSet: (pid: string, scope: number) => invoke<void>("prompt_always_phone_set", { pid, scope }),
  /** 본문 선택지·설문 답 보내기 — 질문의 화면 전용 칸(placeholder)은 빼고 보낸다 */
  promptSubmit: (sessionId: string, turnId: number, questions: PQuestion[], answers: PAnswer[]) =>
    invoke<{ rid: string; state: string | null }>("prompt_submit", {
      sessionId,
      turnId,
      questions: questions.map(({ text, kind, options, required, secret }) => ({ text, kind, options, required, secret })),
      answers,
    }),
  promptSent: (sessionId: string) => invoke<SentPrompt[]>("prompt_sent", { sessionId }),
  /** 반드시 답해야 할 사항 — 모든 세션(오래된 것 먼저) · 한 세션(열린 항목 + 닫힌 까닭) */
  mustList: () => invoke<MustItem[]>("must_list"),
  mustSession: (sessionId: string) => invoke<MustSession>("must_session", { sessionId }),
  /** [답하지 않겠습니다] — 확인 단계 뒤에만. notify = 세션에 알림 · 아니면 알리지 않고 닫기. 훅 요청은 화면에 보인 digest 와 함께 */
  mustDecline: (sessionId: string, key: string, notify: boolean, reason: string | null, digest: string | null) =>
    invoke<{ how: string; at: string; reason: string | null; note?: string | null }>("must_decline", { sessionId, key, notify, reason, digest }),
  /** 저장 대화상자를 띄워 고른 곳에만 .md 로 저장. 취소하면 false */
  saveMarkdown: (defaultName: string, content: string) => invoke<boolean>("save_markdown", { defaultName, content }),
  revealDataDir: () => invoke<void>("reveal_data_dir"),
};

export const FINISHED: Status[] = ["done", "interrupted", "stopped"];
export const isFinished = (s: Status) => FINISHED.includes(s);
export const isUnread = (t: Turn) => isFinished(t.status) && !t.read_at;

/** IDE 확장 한 줄(Rust `session_ide::IdeRow`) */
export interface IdeExtRow {
  id: string;
  name: string;
  /** 명령줄 도구를 찾았나(설치 단추를 쓸 수 있나) */
  cli: boolean;
  /** 설치된 확장 판(없으면 null) */
  installed: string | null;
  /** 이 앱이 넣는 판 */
  bundled: string;
  /** 지금 이 앱과 연결된 그 IDE 창 수 */
  connected: number;
}
