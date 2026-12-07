import { useEffect, useRef, useState } from 'react';
import {
  Play,
  Pause,
  SkipBack,
  SkipForward,
  Check,
  Loader2,
  AlertCircle,
  Send,
  Download,
  Upload,
  Clapperboard,
  Film,
  Scissors,
  Layers,
} from 'lucide-react';
import { api, formatTimecode } from '../api';
import type { EditBlueprint, EditStyle, JobState } from '../types';
import { FALLBACK_STYLES, StyleGallery } from './StyleGallery';
import { BlueprintCard, DraftStylePreview } from './BlueprintCard';

interface ProgramMonitorProps {
  activeJob: JobState | null;
  playheadSec: number;
  onSeek: (sec: number) => void;
  onQuickStart: (slash: string, text: string) => void;
  onTriggerUpload: () => void;
  onOpenMovieBox: () => void;
  styles: EditStyle[];
  selectedStyle: string | null;
  onSelectStyle: (id: string | null) => void;
  attachedCount: number;
  renderingFinal: boolean;
  onRenderFinal: (jobId: string) => void;
  onNewEdit: () => void;
  musicUrl: string;
  durationSec: number | null;
  captionsText: string;
  latestBlueprint?: EditBlueprint | null;
}

export function ProgramMonitor({
  activeJob,
  playheadSec,
  onSeek,
  onQuickStart,
  onTriggerUpload,
  onOpenMovieBox,
  styles,
  selectedStyle,
  onSelectStyle,
  attachedCount,
  renderingFinal,
  onRenderFinal,
  onNewEdit,
  musicUrl,
  durationSec,
  captionsText,
  latestBlueprint,
}: ProgramMonitorProps) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [sendingPremiere, setSendingPremiere] = useState(false);
  const [exportToast, setExportToast] = useState<string | null>(null);
  const styleList = styles.length ? styles : FALLBACK_STYLES;
  const activeStyleObj = selectedStyle ? styleList.find((s) => s.id === selectedStyle) ?? null : null;

  const tl = activeJob?.timeline ?? null;
  const duration = tl?.duration_sec ?? 0;
  const fps = tl?.fps ?? 30;
  const hasPreviewVideo = Boolean(activeJob?.exports?.preview_video);
  const previewSrc =
    activeJob && hasPreviewVideo ? api.downloadUrl(activeJob.id, 'preview_video') : null;

  const keyframes = Array.isArray(activeJob?.analysis_summary?.keyframes)
    ? (activeJob?.analysis_summary?.keyframes as string[])
    : [];
  const motionSheetUrl =
    typeof activeJob?.analysis_summary?.motion_sheet === 'string'
      ? activeJob.analysis_summary.motion_sheet
      : null;

  // Sync external timeline scrub into HTML5 video element
  useEffect(() => {
    const el = videoRef.current;
    if (!el) return;
    if (Math.abs(el.currentTime - playheadSec) > 0.18) {
      el.currentTime = playheadSec;
    }
  }, [playheadSec]);

  const togglePlay = () => {
    const el = videoRef.current;
    if (!el) return;
    if (el.paused) {
      el.play().catch(() => {});
      setPlaying(true);
    } else {
      el.pause();
      setPlaying(false);
    }
  };

  const handleSendPremiere = async () => {
    if (!activeJob) return;
    setSendingPremiere(true);
    setExportToast(null);
    try {
      const res = await api.sendToPremiere(activeJob.id);
      setExportToast(res.message);
    } catch (err) {
      setExportToast(err instanceof Error ? err.message : 'Failed to reach Premiere bridge');
    } finally {
      setSendingPremiere(false);
    }
  };

  const isRunning = activeJob?.status === 'running' || activeJob?.status === 'queued';
  const doneSteps = activeJob?.steps.filter((s) => s.status === 'done').length ?? 0;
  const totalSteps = activeJob?.steps.length ?? 0;

  return (
    <section className="flex-1 min-w-0 bg-[#101113] flex flex-col min-h-0">
      {/* Monitor Sub-header */}
      <div className="h-9 shrink-0 bg-[#181A1D] border-b border-[#2B2E33] px-3 flex items-center justify-between text-xs">
        <div className="flex items-center gap-3">
          <span className="font-medium text-[#E8E6E1]">Program monitor</span>
          {activeJob?.analysis_summary && (
            <div className="hidden md:flex items-center gap-2 font-mono text-[11px] text-[#93979F] tabular-nums">
              {typeof activeJob.analysis_summary.bpm === 'number' && (
                <span>{Number(activeJob.analysis_summary.bpm).toFixed(1)} BPM</span>
              )}
              {typeof activeJob.analysis_summary.shots === 'number' && (
                <span>{String(activeJob.analysis_summary.shots)} cuts</span>
              )}
              {activeJob.analysis_summary.director_used === true && (
                <span className="text-[#E5A00D]">AI directed</span>
              )}
            </div>
          )}
        </div>

        <div className="font-mono text-xs text-[#E5A00D] tabular-nums">
          {formatTimecode(playheadSec, fps)}
          {duration > 0 && (
            <span className="text-[#666B73]"> / {formatTimecode(duration, fps)}</span>
          )}
        </div>
      </div>

      {/* Main Monitor Viewport */}
      <div className="flex-1 min-h-0 relative flex flex-col items-center justify-center p-4 overflow-hidden monitor-grid">
        {!activeJob ? (
          <div className="w-full max-w-[660px] flex flex-col gap-5 cc-fade-in overflow-y-auto max-h-full py-2">
            <div>
              <p className="text-[10.5px] uppercase tracking-[0.2em] text-[#f0a81c] mb-2 font-medium">
                Setup less · Create more
              </p>
              <h1 className="cc-hero-title text-[34px] leading-[1.04]">What are we making today?</h1>
              <p className="text-[13px] text-[#a2a5ad] mt-2 max-w-[520px] leading-relaxed">
                Pull scenes straight from MovieBox, drop your own clips, or paste a link. Pick a style and CutCraft cuts it
                on the beat with motion-blurred, velocity-matched transitions that just flow.
              </p>
            </div>

            <StyleGallery styles={styles} selected={selectedStyle} onSelect={onSelectStyle} />

            {activeStyleObj ? (
              <DraftStylePreview
                style={activeStyleObj}
                musicUrl={musicUrl}
                durationSec={durationSec}
                captionsText={captionsText}
              />
            ) : latestBlueprint ? (
              <BlueprintCard blueprint={latestBlueprint} />
            ) : null}

            <div className="flex flex-wrap items-center gap-2">
              <button
                onClick={onTriggerUpload}
                className="h-9 px-4 rounded-lg bg-[#f0a81c] hover:bg-[#ffc04d] text-[#141517] text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer transition-colors"
              >
                <Upload className="w-4 h-4" />
                <span>Import clips</span>
              </button>
              <button
                onClick={onOpenMovieBox}
                className="h-9 px-4 rounded-lg border border-[#3a3d44] hover:border-[#f0a81c]/70 bg-[#1a1b1f] hover:bg-[#f0a81c]/[0.08] text-[#ecebe7] text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer transition-colors"
              >
                <Clapperboard className="w-4 h-4 text-[#f0a81c]" />
                <span>Browse MovieBox</span>
              </button>
              <span className="text-[11.5px] text-[#8d9099]">
                {attachedCount > 0
                  ? `${attachedCount} clip${attachedCount > 1 ? 's' : ''} ready — hit Edit in the Director panel →`
                  : 'grab highlights from any movie or episode'}
              </span>
            </div>

            <div className="grid grid-cols-3 gap-2">
              {[
                { slash: '/reel-recreate', label: 'Recreate a reel', icon: Film, text: 'Recreate the vibe of this reel: ' },
                { slash: '/smart-clean', label: 'Clean dead air', icon: Scissors, text: 'Remove silences and add punch-in jump cuts' },
                { slash: '/horror-edit', label: 'Horror edit (legacy)', icon: Layers, text: 'Cut a tense dark horror edit with dread buildup and stings: ' },
              ].map((q) => (
                <button
                  key={q.slash}
                  onClick={() => onQuickStart(q.slash, q.text)}
                  className="text-left px-3 py-2 rounded-lg border border-[#24262b] hover:border-[#3a3d44] bg-[#131417] hover:bg-[#18191d] cursor-pointer transition-colors"
                >
                  <div className="flex items-center justify-between">
                    <q.icon className="w-3.5 h-3.5 text-[#8d9099]" />
                    <span className="font-mono text-[9.5px] text-[#6b6f78]">{q.slash}</span>
                  </div>
                  <p className="text-[11.5px] font-medium text-[#d6d4cf] mt-1">{q.label}</p>
                </button>
              ))}
            </div>
          </div>
        ) : isRunning ? (
          /* Live Rust + AI Pipeline Execution Readout */
          <div className="w-full max-w-2xl cc-surface rounded-2xl p-5 cc-fade-in">
            <div className="flex items-center justify-between mb-2">
              <div className="flex items-center gap-2">
                <Loader2 className="w-4 h-4 text-[#E5A00D] animate-spin" />
                <span className="text-sm font-medium text-[#E8E6E1]">
                  {activeJob.skill_name}
                </span>
              </div>
              <span className="font-mono text-xs text-[#93979F] tabular-nums">
                {doneSteps}/{totalSteps} steps · {totalSteps - doneSteps} left · {activeJob.elapsed_sec.toFixed(1)}s
              </span>
            </div>
            <div className="h-1.5 rounded-full bg-[#24262b] overflow-hidden mb-4">
              <div
                className="h-full cc-progress rounded-full"
                style={{
                  width: `${Math.max(
                    3,
                    activeJob.steps.reduce(
                      (acc, st) => acc + (st.status === 'done' || st.status === 'skipped' ? 100 : st.status === 'working' ? st.progress_pct : 0),
                      0
                    ) / Math.max(1, totalSteps)
                  )}%`,
                }}
              />
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
              {activeJob.steps.map((st, idx) => (
                <div
                  key={st.id}
                  className={`px-2.5 py-2 rounded-lg border text-xs ${
                    st.status === 'working'
                      ? 'bg-[#E5A00D]/10 border-[#E5A00D]/50 text-[#E8E6E1]'
                      : st.status === 'done'
                        ? 'bg-[#141517] border-[#3F7D58]/50 text-[#C8C7C2]'
                        : st.status === 'failed'
                          ? 'bg-[#E06C75]/10 border-[#E06C75]/50 text-[#F3B3B8]'
                          : 'bg-[#141517] border-[#2B2E33] text-[#666B73]'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2 mb-1">
                    <span className="font-mono text-[10px] text-[#666B73]">
                      {String(idx + 1).padStart(2, '0')}
                    </span>
                    {st.status === 'done' ? (
                      <Check className="w-3 h-3 text-[#5DC284]" />
                    ) : st.status === 'working' ? (
                      <Loader2 className="w-3 h-3 text-[#E5A00D] animate-spin" />
                    ) : st.status === 'failed' ? (
                      <AlertCircle className="w-3 h-3 text-[#E06C75]" />
                    ) : null}
                  </div>
                  <p className="font-medium truncate">{st.label}</p>
                  {st.detail && (
                    <p className="text-[10.5px] text-[#93979F] truncate mt-0.5" title={st.detail}>
                      {st.detail}
                    </p>
                  )}
                  <div className="mt-1.5 h-[3px] rounded-full bg-[#24262b] overflow-hidden">
                    {st.status === 'working' ? (
                      st.progress_pct > 2 ? (
                        <div className="h-full cc-progress" style={{ width: `${st.progress_pct}%` }} />
                      ) : (
                        <div className="h-full w-full cc-progress-indeterminate" />
                      )
                    ) : st.status === 'done' ? (
                      <div className="h-full w-full bg-[#5dd39e]/70" />
                    ) : null}
                  </div>
                </div>
              ))}
            </div>
          </div>
        ) : activeJob.status === 'failed' ? (
          <div className="max-w-lg bg-[#181A1D] border border-[#E06C75]/50 rounded-[3px] p-4">
            <div className="flex items-center gap-2 text-[#E06C75] text-sm font-medium mb-1">
              <AlertCircle className="w-4 h-4" />
              <span>Pipeline stopped</span>
            </div>
            <p className="text-xs text-[#C8C7C2] leading-relaxed">
              {activeJob.error || activeJob.assistant_message}
            </p>
          </div>
        ) : (
          /* Completed Sequence Program Monitor + Keyframe Filmstrip */
          <div className="w-full h-full flex flex-col items-center justify-center gap-2.5 min-h-0">
            <div className="flex-1 min-h-0 w-full flex items-center justify-center relative">
              {previewSrc ? (
                <div className="relative h-full max-h-full aspect-[9/16] flex items-center justify-center bg-black cc-phone overflow-hidden">
                  <video
                    ref={videoRef}
                    src={previewSrc}
                    poster={keyframes[0]}
                    preload="auto"
                    playsInline
                    onTimeUpdate={(e) => onSeek(e.currentTarget.currentTime)}
                    onPlay={() => setPlaying(true)}
                    onPause={() => setPlaying(false)}
                    onClick={togglePlay}
                    className="w-full h-full object-contain bg-black cursor-pointer cc-fade-in"
                  />
                  {!playing && (
                    <button
                      onClick={togglePlay}
                      title="Play edit preview"
                      className="absolute inset-0 m-auto w-14 h-14 rounded-full bg-black/55 hover:bg-[#f0a81c] text-white hover:text-[#141517] border border-white/20 backdrop-blur-sm flex items-center justify-center cursor-pointer transition-all"
                    >
                      <Play className="w-6 h-6 fill-current ml-0.5" />
                    </button>
                  )}
                </div>
              ) : (
                <div className="h-full max-h-[240px] aspect-[9/16] bg-[#141517] border border-[#2B2E33] flex flex-col items-center justify-center p-4 text-center">
                  <span className="font-mono text-xs text-[#E5A00D] mb-1">
                    {tl?.width ?? 1080}×{tl?.height ?? 1920}
                  </span>
                  <p className="text-xs text-[#E8E6E1] font-medium">
                    {tl?.name ?? 'Storyboard sequence'}
                  </p>
                  <p className="text-[11px] text-[#93979F] mt-1">
                    {tl?.video_tracks[0]?.clips.length ?? 0} clips compiled for Premiere Pro
                  </p>
                </div>
              )}
            </div>

            {/* Shot Keyframe Filmstrip */}
            {(keyframes.length > 0 || motionSheetUrl) && (
              <div className="w-full max-w-3xl overflow-x-auto flex items-center gap-1.5 pb-0.5 shrink-0">
                {motionSheetUrl && (
                  <a
                    href={motionSheetUrl}
                    target="_blank"
                    rel="noreferrer"
                    title="Open 4×4 multi-frame motion sheet (consecutive frames in 1 image)"
                    className="shrink-0 h-11 px-2 rounded-[3px] bg-[#181a20] border border-[#f0a81c]/45 hover:border-[#f0a81c] flex flex-col items-center justify-center text-[9px] font-mono text-[#ffd98a]"
                  >
                    <span>4×4</span>
                    <span className="text-[#8d9099]">Motion</span>
                  </a>
                )}
                {keyframes.map((url, idx) => {
                  const clip = tl?.video_tracks[0]?.clips[idx];
                  return (
                    <button
                      key={url}
                      onClick={() => clip && onSeek(clip.start_sec)}
                      title={clip ? `Jump to ${clip.name} (${formatTimecode(clip.start_sec, fps)})` : `Shot ${idx + 1}`}
                      className="shrink-0 h-11 aspect-[9/16] bg-[#141517] border border-[#2B2E33] hover:border-[#E5A00D] overflow-hidden relative cursor-pointer"
                    >
                      <img
                        src={url}
                        alt={`Shot ${idx + 1}`}
                        className="w-full h-full object-cover"
                      />
                      <span className="absolute bottom-0 right-0 bg-black/75 font-mono text-[9px] px-1 text-[#E8E6E1]">
                        {idx + 1}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Bottom Transport & Premiere Export Strip */}
      <div className="h-11 shrink-0 bg-[#181A1D] border-t border-[#2B2E33] px-3 flex items-center justify-between gap-2">
        {/* Playback Controls */}
        <div className="flex items-center gap-1">
          <button
            onClick={() => onSeek(0)}
            disabled={!tl}
            title="Jump to start"
            className="w-7 h-7 rounded-[2px] hover:bg-[#25282D] disabled:opacity-30 flex items-center justify-center text-[#C8C7C2] cursor-pointer"
          >
            <SkipBack className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={togglePlay}
            disabled={!previewSrc}
            title={playing ? 'Pause' : 'Play'}
            className="w-8 h-7 rounded-[2px] bg-[#22252A] hover:bg-[#2D3138] disabled:opacity-30 border border-[#32363D] flex items-center justify-center text-[#E8E6E1] cursor-pointer"
          >
            {playing ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5" />}
          </button>
          <button
            onClick={() => onSeek(duration)}
            disabled={!tl}
            title="Jump to end"
            className="w-7 h-7 rounded-[2px] hover:bg-[#25282D] disabled:opacity-30 flex items-center justify-center text-[#C8C7C2] cursor-pointer"
          >
            <SkipForward className="w-3.5 h-3.5" />
          </button>
        </div>

        {/* Export Actions */}
        {activeJob?.exports ? (
          <div className="flex items-center gap-1.5 overflow-x-auto">
            {exportToast && (
              <span className="text-[11px] text-[#93979F] truncate max-w-[220px] hidden xl:inline">
                {exportToast}
              </span>
            )}
            <button
              onClick={handleSendPremiere}
              disabled={sendingPremiere}
              className="h-7 px-3 rounded-[3px] bg-[#E5A00D] hover:bg-[#F0AE24] text-[#141517] font-medium text-xs flex items-center gap-1.5 cursor-pointer shrink-0 transition-colors"
            >
              {sendingPremiere ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Send className="w-3.5 h-3.5" />
              )}
              <span>Send to Premiere</span>
            </button>
            <button
              onClick={onNewEdit}
              title="Start a new edit"
              className="h-7 px-2.5 rounded-md hover:bg-[#2C3037] text-xs text-[#a2a5ad] hover:text-[#ecebe7] shrink-0 cursor-pointer"
            >
              New edit
            </button>

            {activeJob.exports.preview_video && (
              <a
                href={api.downloadUrl(activeJob.id, 'preview_video')}
                download={`${activeJob.timeline?.name || 'cutcraft'}.mp4`}
                title="Download the rendered 60fps MP4"
                className="h-7 px-2.5 rounded-md bg-[#22252A] hover:bg-[#2C3037] border border-[#5DC284]/45 text-xs text-[#9AD4AF] flex items-center gap-1 shrink-0"
              >
                <Download className="w-3 h-3 text-[#5DC284]" />
                <span>.mp4</span>
              </a>
            )}
            {activeJob.exports.final_video ? (
              <a
                href={api.downloadUrl(activeJob.id, 'final_video')}
                download
                title="Download the full-quality 1080×1920 60fps render"
                className="h-7 px-2.5 rounded-md bg-[#5dd39e]/15 hover:bg-[#5dd39e]/25 border border-[#5DC284]/60 text-xs text-[#bdf0d6] font-medium flex items-center gap-1 shrink-0"
              >
                <Download className="w-3 h-3" />
                <span>1080p .mp4</span>
              </a>
            ) : activeJob.analysis_summary?.quality === 'preview' ? (
              <button
                onClick={() => onRenderFinal(activeJob.id)}
                disabled={renderingFinal}
                title="Re-render this edit at full 1080×1920 quality"
                className="h-7 px-2.5 rounded-md bg-[#22252A] hover:bg-[#2C3037] border border-[#5DC284]/45 text-xs text-[#9AD4AF] flex items-center gap-1 shrink-0 cursor-pointer disabled:opacity-60"
              >
                {renderingFinal ? <Loader2 className="w-3 h-3 animate-spin" /> : <Film className="w-3 h-3" />}
                <span>{renderingFinal ? 'Rendering 1080p…' : 'Render 1080p'}</span>
              </button>
            ) : null}
            {activeJob.exports.premiere_xml && (
              <a
                href={api.downloadUrl(activeJob.id, 'premiere_xml')}
                download
                title="Adobe Premiere Pro FCP7 XML (includes A2 Auto-SFX)"
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#32363D] text-xs text-[#E8E6E1] flex items-center gap-1 shrink-0"
              >
                <Download className="w-3 h-3 text-[#93979F]" />
                <span>Premiere .xml</span>
              </a>
            )}
            {activeJob.exports.after_effects_jsx && (
              <a
                href={api.downloadUrl(activeJob.id, 'after_effects_jsx')}
                download
                title="Adobe After Effects ExtendScript with Bezier speed ramps, shake, flash, grade & SFX"
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#E5A00D]/40 text-xs text-[#F3D082] flex items-center gap-1 shrink-0"
              >
                <Download className="w-3 h-3 text-[#E5A00D]" />
                <span>AE .jsx</span>
              </a>
            )}
            {activeJob.exports.captions_srt && (
              <a
                href={api.downloadUrl(activeJob.id, 'captions_srt')}
                download
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#32363D] text-xs text-[#E8E6E1] flex items-center gap-1 shrink-0"
              >
                <span>.srt</span>
              </a>
            )}
            {activeJob.exports.otio_json && (
              <a
                href={api.downloadUrl(activeJob.id, 'otio_json')}
                download
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#32363D] text-xs text-[#93979F] hover:text-[#E8E6E1] flex items-center shrink-0"
              >
                <span>.otio</span>
              </a>
            )}
            {activeJob.exports.extendscript_jsx && (
              <a
                href={api.downloadUrl(activeJob.id, 'extendscript_jsx')}
                download
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#32363D] text-xs text-[#93979F] hover:text-[#E8E6E1] flex items-center shrink-0"
              >
                <span>.jsx</span>
              </a>
            )}
          </div>
        ) : (
          <span className="text-[11px] text-[#666B73]">
            Premiere XML, OTIO, SRT, and ExtendScript export on completion
          </span>
        )}
      </div>
    </section>
  );
}
