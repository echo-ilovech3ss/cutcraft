// Exact TypeScript mirrors of backend/src/models.rs, config.rs, and exporters/premiere_bridge.rs

export type MediaType = 'video' | 'audio' | 'image' | 'placeholder';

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

export interface ClipItem {
  id: string;
  name: string;
  asset_id: string;
  start_sec: number;
  end_sec: number;
  source_in_sec: number;
  source_out_sec: number;
  speed: number;
  motion: MotionTransform | null;
  opacity: number | null;
  volume_db: number | null;
  label: string | null;
  notes: string | null;
  linked_clip_id: string | null;
}

export type TransitionKind = 'cross_dissolve' | 'dip_to_black' | 'whip_flash';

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
  style: string | null;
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

export interface ShotSegment {
  index: number;
  start_sec: number;
  end_sec: number;
  duration_sec: number;
  motion_type: string;
  avg_motion: number;
  framing: string;
  keyframe_path: string | null;
  description: string | null;
}

export interface TimeInterval {
  start_sec: number;
  end_sec: number;
}

export interface AudioAnalysis {
  bpm: number;
  beats_sec: number[];
  strong_onsets_sec: number[];
  speech_segments: TimeInterval[];
  silence_segments: TimeInterval[];
  duration_sec: number;
}

export interface ReferenceAnalysis {
  probe: VideoProbe;
  shots: ShotSegment[];
  audio: AudioAnalysis;
  captions: CaptionCue[];
}

export interface SkillManifest {
  id: string;
  name: string;
  slash_command: string;
  description: string;
  category: string;
  builtin_pipeline: string | null;
  entry_script: string | null;
  templates: string[];
  tags: string[];
  source_dir: string;
  instructions_markdown: string;
}

export type StepStatus = 'waiting' | 'working' | 'done' | 'skipped' | 'failed';

export interface WorkflowStep {
  id: string;
  label: string;
  status: StepStatus;
  progress_pct: number;
  detail: string | null;
}

export type JobStatus = 'queued' | 'running' | 'completed' | 'failed';

export interface JobExports {
  premiere_xml: string | null;
  otio_json: string | null;
  extendscript_jsx: string | null;
  captions_srt: string | null;
  timeline_json: string | null;
  preview_video: string | null;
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
  error: string | null;
  timeline: TimelineIR | null;
  exports: JobExports | null;
  analysis_summary: Record<string, unknown> | null;
}

export interface ChatRunRequest {
  message: string;
  skill_id?: string | null;
  model?: string | null;
  media_urls?: string[];
  local_files?: string[];
  options?: Record<string, unknown>;
}

export interface ModelPreset {
  id: string;
  label: string;
  provider: string;
  base_url: string;
  model_name: string;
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
  last_event: string | null;
}

export interface SendToPremiereResponse {
  sent_to_clients: number;
  xml_path: string;
  srt_path: string | null;
  message: string;
}

export interface UploadResponse {
  files: VideoProbe[];
}
