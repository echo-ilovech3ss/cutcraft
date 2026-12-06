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
  Film,
  Scissors,
  Layers,
} from 'lucide-react';
import { api, formatTimecode } from '../api';
import type { JobState } from '../types';

interface ProgramMonitorProps {
  activeJob: JobState | null;
  playheadSec: number;
  onSeek: (sec: number) => void;
  onQuickStart: (slash: string, text: string) => void;
  onTriggerUpload: () => void;
}

export function ProgramMonitor({
  activeJob,
  playheadSec,
  onSeek,
  onQuickStart,
  onTriggerUpload,
}: ProgramMonitorProps) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [sendingPremiere, setSendingPremiere] = useState(false);
  const [exportToast, setExportToast] = useState<string | null>(null);

  const tl = activeJob?.timeline ?? null;
  const duration = tl?.duration_sec ?? 0;
  const fps = tl?.fps ?? 30;
  const hasPreviewVideo = Boolean(activeJob?.exports?.preview_video);
  const previewSrc =
    activeJob && hasPreviewVideo ? api.downloadUrl(activeJob.id, 'preview_video') : null;

  const keyframes = Array.isArray(activeJob?.analysis_summary?.keyframes)
    ? (activeJob?.analysis_summary?.keyframes as string[])
    : [];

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
          /* Clean Calibrated Standby Frame (No SaaS/blog hero!) */
          <div className="w-full max-w-xl flex flex-col items-center gap-5">
            <div className="w-full aspect-[16/9] max-h-[260px] bg-[#141517] border border-[#2B2E33] relative flex flex-col items-center justify-center p-6">
              {/* Broadcast title-safe corner ticks */}
              <div className="absolute top-3 left-3 w-3 h-3 border-t border-l border-[#3A3E45]" />
              <div className="absolute top-3 right-3 w-3 h-3 border-t border-r border-[#3A3E45]" />
              <div className="absolute bottom-3 left-3 w-3 h-3 border-b border-l border-[#3A3E45]" />
              <div className="absolute bottom-3 right-3 w-3 h-3 border-b border-r border-[#3A3E45]" />

              <p className="text-sm font-medium text-[#E8E6E1] mb-1">
                No sequence loaded
              </p>
              <p className="text-xs text-[#93979F] text-center max-w-sm mb-4">
                Paste an Instagram, TikTok, or YouTube URL in the Director panel, or import local footage to compile a Premiere Pro timeline.
              </p>
              <button
                onClick={onTriggerUpload}
                className="h-8 px-3.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#3A3E45] text-xs text-[#E8E6E1] flex items-center gap-2 cursor-pointer transition-colors"
              >
                <Upload className="w-3.5 h-3.5 text-[#E5A00D]" />
                <span>Import source clips</span>
              </button>
            </div>

            {/* Hardware-flat workflow presets */}
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2 w-full">
              <button
                onClick={() =>
                  onQuickStart(
                    '/movie-edit',
                    'Build a viral 9:16 Lanterns / cinema hype edit with Bezier speed ramps and beat-drop flashes from my footage: '
                  )
                }
                className="text-left px-3 py-2.5 bg-[#181A1D] hover:bg-[#202328] border border-[#2B2E33] hover:border-[#3A3E45] rounded-[3px] cursor-pointer transition-colors"
              >
                <div className="flex items-center justify-between mb-1">
                  <Film className="w-3.5 h-3.5 text-[#E5A00D]" />
                  <span className="font-mono text-[10px] text-[#93979F]">/movie-edit</span>
                </div>
                <p className="text-xs font-medium text-[#E8E6E1]">Movie / Lanterns edit</p>
              </button>

              <button
                onClick={() =>
                  onQuickStart(
                    '/horror-edit',
                    'Cut a tense dark horror edit with dread buildup, sting hits, shake, and cold contrast: '
                  )
                }
                className="text-left px-3 py-2.5 bg-[#181A1D] hover:bg-[#202328] border border-[#2B2E33] hover:border-[#3A3E45] rounded-[3px] cursor-pointer transition-colors"
              >
                <div className="flex items-center justify-between mb-1">
                  <Scissors className="w-3.5 h-3.5 text-[#93979F]" />
                  <span className="font-mono text-[10px] text-[#93979F]">/horror-edit</span>
                </div>
                <p className="text-xs font-medium text-[#E8E6E1]">Horror cinema edit</p>
              </button>

              <button
                onClick={() =>
                  onQuickStart(
                    '/dark-psychology',
                    'Assemble a dark psychology short with 1.8s visual resets, slow creeping zooms, and punchy hook captions: '
                  )
                }
                className="text-left px-3 py-2.5 bg-[#181A1D] hover:bg-[#202328] border border-[#2B2E33] hover:border-[#3A3E45] rounded-[3px] cursor-pointer transition-colors"
              >
                <div className="flex items-center justify-between mb-1">
                  <Layers className="w-3.5 h-3.5 text-[#93979F]" />
                  <span className="font-mono text-[10px] text-[#93979F]">/dark-psychology</span>
                </div>
                <p className="text-xs font-medium text-[#E8E6E1]">Dark psychology short</p>
              </button>
            </div>
          </div>
        ) : isRunning ? (
          /* Live Rust + AI Pipeline Execution Readout */
          <div className="w-full max-w-2xl bg-[#181A1D] border border-[#2B2E33] rounded-[3px] p-4">
            <div className="flex items-center justify-between mb-3">
              <div className="flex items-center gap-2">
                <Loader2 className="w-4 h-4 text-[#E5A00D] animate-spin" />
                <span className="text-sm font-medium text-[#E8E6E1]">
                  {activeJob.skill_name}
                </span>
              </div>
              <span className="font-mono text-xs text-[#93979F] tabular-nums">
                {doneSteps}/{totalSteps} steps · {activeJob.elapsed_sec.toFixed(1)}s
              </span>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
              {activeJob.steps.map((st, idx) => (
                <div
                  key={st.id}
                  className={`px-2.5 py-2 rounded-[2px] border text-xs ${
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
                    <p className="text-[10.5px] text-[#93979F] truncate mt-0.5">
                      {st.detail}
                    </p>
                  )}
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
            <div className="flex-1 min-h-0 w-full flex items-center justify-center">
              {previewSrc ? (
                <video
                  ref={videoRef}
                  src={previewSrc}
                  playsInline
                  onTimeUpdate={(e) => onSeek(e.currentTarget.currentTime)}
                  onPlay={() => setPlaying(true)}
                  onPause={() => setPlaying(false)}
                  onClick={togglePlay}
                  className="max-h-full max-w-full bg-black border border-[#2B2E33] cursor-pointer"
                />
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
            {keyframes.length > 0 && (
              <div className="w-full max-w-3xl overflow-x-auto flex items-center gap-1.5 pb-0.5 shrink-0">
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

            {activeJob.exports.preview_video && (
              <a
                href={api.downloadUrl(activeJob.id, 'preview_video')}
                download={`${activeJob.timeline?.name || 'cutcraft'}_2026_VFX.mp4`}
                title="Download rendered 60fps 2026 VFX MP4"
                className="h-7 px-2.5 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#5DC284]/45 text-xs text-[#9AD4AF] flex items-center gap-1 shrink-0"
              >
                <Download className="w-3 h-3 text-[#5DC284]" />
                <span>VFX .mp4</span>
              </a>
            )}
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
