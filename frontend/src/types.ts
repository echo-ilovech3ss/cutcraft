export type MediaType = 'video' | 'audio' | 'image' | 'placeholder';
export type TransitionKind = 'cross_dissolve' | 'dip_to_black' | 'whip_flash';
export type StepStatus = 'waiting' | 'working' | 'done' | 'skipped' | 'failed';
export type JobStatus = 'queued' | 'running' | 'completed' | 'failed';

export type ProviderKind =
  | 'agy_cli'
  | 'claude_cli'
  | 'gemini_cli'
  | 'opencode_cli'
  | 'openai_compatible'
  | 'anthropic'
  | 'gemini'
  | 'deterministic';

export type IntelligenceMode = 'director' | 'router' | 'off';

export interface ScalarKeyframe {
  time_sec: number;
  value: number;
}

export interface PositionKeyframe {
  time_sec: number;
  x: number;
  y: number;
}

export interface MotionTransform {
  scale: number;
  center_x: number;
  center_y: number;
  rotation: number;
  scale_keyframes: ScalarKeyframe[];
  position_keyframes: PositionKeyframe[];
}

export interface MediaAsset {
  id: string;
  name: string;
  path: string;
  media_type: MediaType;
  duration_sec: number;
  fps: number;
  width: number;
  height: number;
  has_audio: boolean;
  sample_rate: number;
  audio_channels: number;
}

export interface ClipItem {
  id: string;
  name: string;
  asset_id: string;
  start_sec: number;
  end_sec: number;
  source_in_sec: number;
  source_out_sec: number;
  speed: number;
  motion?: MotionTransform | null;
  opacity?: number | null;
  volume_db?: number | null;
  label?: string | null;
  notes?: string | null;
  linked_clip_id?: string | null;
}

export interface TransitionItem {
  kind: TransitionKind;
  start_sec: number;
  end_sec: number;
  alignment: string;
}

export interface Track {
  index: number;
  name: string;
  clips: ClipItem[];
  transitions: TransitionItem[];
}

export interface CaptionCue {
  index: number;
  start_sec: number;
  end_sec: number;
  text: string;
  style?: string | null;
}

export interface TimelineMarker {
  name: string;
  comment: string;
  time_sec: number;
  color: string;
}

export interface TimelineIR {
  id: string;
  name: string;
  width: number;
  height: number;
  fps: number;
  ntsc: boolean;
  sample_rate: number;
  duration_sec: number;
  assets: MediaAsset[];
  video_tracks: Track[];
  audio_tracks: Track[];
  captions: CaptionCue[];
  markers: TimelineMarker[];
  metadata: Record<string, unknown>;
}

export interface VideoProbe {
  path: string;
  filename: string;
  width: number;
  height: number;
  fps: number;
  duration_sec: number;
  has_audio: boolean;
  sample_rate: number;
  audio_channels: number;
  codec: string;
}

export interface SkillManifest {
  id: string;
  name: string;
  slash_command: string;
  description: string;
  category: string;
  builtin_pipeline?: string | null;
  entry_script?: string | null;
  templates: string[];
  tags: string[];
  source_dir: string;
  instructions_markdown: string;
  /** "skill" (default), "conductor", "specialist" or "bible". */
  role?: string;
  specialists?: string[];
}

export interface WorkflowStep {
  id: string;
  label: string;
  status: StepStatus;
  progress_pct: number;
  detail?: string | null;
}

export interface JobExports {
  premiere_xml?: string | null;
  after_effects_jsx?: string | null;
  otio_json?: string | null;
  extendscript_jsx?: string | null;
  captions_srt?: string | null;
  timeline_json?: string | null;
  preview_video?: string | null;
  final_video?: string | null;
}

export interface EditStyle {
  id: string;
  label: string;
  tagline: string;
  framing: string;
  framing_label: string;
  grade_summary: string;
  pace_summary: string;
  caption_style_label: string;
  swatch: string[];
  pre_shot_sec: number;
  post_shot_sec: number;
  drop_ratio: number;
  target_sec: number;
  ramps: boolean;
}

export interface QuestionOption {
  label: string;
  description?: string | null;
  value: string;
  recommended: boolean;
}

export interface DirectorQuestion {
  id: string;
  header: string;
  question: string;
  multi_select: boolean;
  options: QuestionOption[];
}

export interface EditBlueprint {
  style_id: string;
  style_label: string;
  framing: string;
  framing_label: string;
  grade_summary: string;
  pace_summary: string;
  transitions: string[];
  duration_sec: number;
  music_mode: string;
  music_plan: string;
  music_url?: string | null;
  dialogue_hook: boolean;
  captions_mode: string;
  captions_style_label: string;
  captions_preview: string[];
  bw_post_drop: boolean;
  swatch: string[];
  director_notes: string;
  sequence_name?: string | null;
  animation_level?: string;
  top_title?: string | null;
  bottom_tag?: string | null;
}

export interface ThreadMessage {
  id: string;
  role: 'user' | 'assistant';
  text: string;
  timestamp: string;
  attachments: string[];
  questions: DirectorQuestion[];
  answered: boolean;
  selected_answers?: Record<string, string[]> | null;
  blueprint?: EditBlueprint | null;
  job_id?: string | null;
}

export interface DirectorThread {
  id: string;
  title: string;
  created_at: string;
  updated_at: string;
  local_files: string[];
  media_urls: string[];
  selected_style?: string | null;
  music_url?: string | null;
  duration_sec?: number | null;
  captions_text?: string | null;
  music_mode?: string | null;
  captions_mode?: string | null;
  dialogue_hook?: boolean | null;
  bw_post_drop?: boolean | null;
  animation_level?: string | null;
  reference_id?: string | null;
  active_job_id?: string | null;
  latest_blueprint?: EditBlueprint | null;
  messages: ThreadMessage[];
}

export interface ThreadMessageRequest {
  text: string;
  local_files: string[];
  media_urls: string[];
  style_id?: string | null;
  music_url?: string | null;
  duration_sec?: number | null;
  captions_text?: string | null;
  answers?: Record<string, string[]> | null;
  auto_build?: boolean;
  animation_level?: string | null;
  /** Reference video whose edit style to recreate. An empty string clears it. */
  reference_id?: string | null;
  model?: string | null;
}

export type ReferenceStatus = 'queued' | 'downloading' | 'analyzing' | 'ready' | 'failed';

export interface PreviewShot {
  start_sec: number;
  end_sec: number;
  motion: string;
  /** Motion energy scaled to 0..1 across the reference. */
  energy: number;
}

export interface DnaPreview {
  dna_version: string;
  duration_sec: number;
  fps: number;
  width: number;
  height: number;
  aspect: string;
  shot_count: number;
  cuts_per_sec: number;
  mean_shot_sec: number;
  median_shot_sec: number;
  shortest_shot_sec: number;
  longest_shot_sec: number;
  shots: PreviewShot[];
  letterboxed: boolean;
  has_audio: boolean;
  bpm?: number | null;
  beat_count: number;
}

export interface ReferenceRecord {
  id: string;
  created_at: string;
  status: ReferenceStatus;
  stage_detail?: string | null;
  source_url?: string | null;
  path?: string | null;
  title?: string | null;
  creator_branding: string[];
  probe?: VideoProbe | null;
  preview?: DnaPreview | null;
  strip_path?: string | null;
  error?: string | null;
}

export interface CreateReferenceRequest {
  url?: string | null;
  path?: string | null;
  creator_handle?: string | null;
}

export interface ThreadTurnResponse {
  thread: DirectorThread;
  job?: JobState | null;
}

export type LibraryStatus = 'queued' | 'downloading' | 'ready' | 'failed';

export interface LibraryItem {
  id: string;
  title: string;
  source: string;
  provider?: string | null;
  season?: number | null;
  episode?: number | null;
  cover_url?: string | null;
  status: LibraryStatus;
  progress_pct: number;
  path?: string | null;
  subtitle_path?: string | null;
  thumb_path?: string | null;
  probe?: VideoProbe | null;
  error?: string | null;
  created_at: string;
}

export interface JobState {
  id: string;
  skill_id: string;
  skill_name: string;
  prompt: string;
  model: string;
  status: JobStatus;
  created_at: string;
  updated_at: string;
  elapsed_sec: number;
  steps: WorkflowStep[];
  assistant_message: string;
  error?: string | null;
  timeline?: TimelineIR | null;
  exports?: JobExports | null;
  analysis_summary?: Record<string, unknown> | null;
}

export interface ChatRunRequest {
  message: string;
  skill_id?: string | null;
  model?: string | null;
  media_urls: string[];
  local_files: string[];
  options?: Record<string, unknown>;
}

export interface ModelPreset {
  id: string;
  label: string;
  provider: string;
  provider_kind: ProviderKind;
  base_url: string;
  model_name: string;
  api_key: string;
  reasoning_effort: string;
  intelligence_mode: IntelligenceMode;
  supports_vision: boolean;
  supports_tools: boolean;
  note: string;
}

export interface AppConfig {
  host: string;
  port: number;
  active_model_id: string;
  api_key: string;
  whisper_base_url: string;
  whisper_api_key: string;
  whisper_model: string;
  extra_skill_dirs: string[];
  models: ModelPreset[];
}

export interface BridgeStatus {
  connected_clients: number;
  last_event?: string | null;
}

export interface SendToPremiereResponse {
  sent_to_clients: number;
  xml_path: string;
  srt_path?: string | null;
  message: string;
}

export interface LlmUsageMetrics {
  input_tokens: number;
  output_tokens: number;
  thinking_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_usd: number;
  resolved_model?: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  latency_ms: number;
  reply?: string | null;
  error?: string | null;
  usage?: LlmUsageMetrics | null;
}

export interface UsageBudget {
  daily_budget_usd: number;
  daily_token_limit: number;
}

export interface UsageEvent {
  timestamp: string;
  job_id?: string | null;
  preset_id: string;
  provider_kind: string;
  model_name: string;
  reasoning_effort: string;
  phase: string;
  input_tokens: number;
  output_tokens: number;
  thinking_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_usd: number;
  duration_ms: number;
  ok: boolean;
}

export interface ModelUsageBreakdown {
  model_name: string;
  provider_kind: string;
  requests: number;
  input_tokens: number;
  output_tokens: number;
  thinking_tokens: number;
  total_tokens: number;
  cost_usd: number;
}

export interface CliToolStatus {
  name: string;
  binary: string;
  installed: boolean;
  note: string;
}

export interface UsageSnapshot {
  budget: UsageBudget;
  today_requests: number;
  today_input_tokens: number;
  today_output_tokens: number;
  today_thinking_tokens: number;
  today_total_tokens: number;
  today_cost_usd: number;
  all_time_requests: number;
  all_time_total_tokens: number;
  all_time_cost_usd: number;
  by_model: ModelUsageBreakdown[];
  recent_events: UsageEvent[];
  cli_tools: CliToolStatus[];
}

export type SelectedTimelineItem =
  | { kind: 'clip'; trackName: string; clip: ClipItem }
  | { kind: 'caption'; caption: CaptionCue }
  | { kind: 'marker'; marker: TimelineMarker };

// ---------------------------------------------------------------- MovieBox source

export interface MbTitle {
  id: string;
  title: string;
  kind: 'movie' | 'series' | 'short' | 'other';
  year?: string | null;
  cover?: string | null;
  backdrop?: string | null;
  genre?: string | null;
  rating?: string | null;
  country?: string | null;
  duration_sec?: number | null;
  seasons?: number | null;
  badge?: string | null;
  has_resource: boolean;
}

export interface MbShelf {
  title: string;
  items: MbTitle[];
}

export interface MbTitleDetails extends Omit<MbTitle, 'seasons'> {
  description: string;
  seasons: { season: number; episodes: number[] }[];
  dubs: { id: string; name: string; original: boolean }[];
}

export interface MbStream {
  url: string;
  resolution?: number | null;
  size_bytes?: number | null;
  codec?: string | null;
  format: 'mp4' | 'dash';
  label: string;
  resource_id?: string | null;
  duration_sec?: number | null;
}

export interface MbSubtitle {
  lang: string;
  name: string;
  url: string;
}

export interface MbStreams {
  streams: MbStream[];
  subtitles: MbSubtitle[];
}

export type MbMode = 'highlights' | 'range' | 'full';

export interface MbUseRequest {
  id: string;
  season: number;
  episode: number;
  title?: string;
  cover_url?: string | null;
  mode: MbMode;
  start_sec?: number;
  duration_sec?: number;
  clips?: number;
  stream_url?: string;
  subtitle_lang?: string;
}
