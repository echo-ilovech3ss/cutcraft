import { useMemo, useState } from 'react';
import {
  Captions,
  Film,
  Flag,
  Gauge,
  Layers,
  Move,
  Music2,
  SlidersHorizontal,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import type {
  CaptionCue,
  ClipItem,
  MediaAsset,
  TimelineIR,
  TimelineMarker,
  Track,
} from '../types';
import { formatTimecode } from '../api';

interface TimelinePreviewProps {
  timeline: TimelineIR;
}

type SelectedItem =
  | { kind: 'clip'; clip: ClipItem; trackName: string; trackType: 'video' | 'audio' }
  | { kind: 'caption'; caption: CaptionCue }
  | { kind: 'marker'; marker: TimelineMarker }
  | null;

const ZOOM_LEVELS = [1, 1.5, 2.5, 4];

function markerColorClass(color: string): string {
  switch (color.toLowerCase()) {
    case 'magenta':
    case 'pink':
    case 'rose':
      return 'bg-fuchsia-400 border-fuchsia-300';
    case 'red':
      return 'bg-rose-400 border-rose-300';
    case 'cyan':
    case 'blue':
      return 'bg-cyan-400 border-cyan-300';
    case 'yellow':
    case 'amber':
    case 'orange':
      return 'bg-amber-400 border-amber-300';
    default:
      return 'bg-emerald-400 border-emerald-300';
  }
}

function markerLineClass(color: string): string {
  switch (color.toLowerCase()) {
    case 'magenta':
    case 'pink':
    case 'rose':
      return 'bg-fuchsia-400/35';
    case 'red':
      return 'bg-rose-400/35';
    case 'cyan':
    case 'blue':
      return 'bg-cyan-400/35';
    case 'yellow':
    case 'amber':
    case 'orange':
      return 'bg-amber-400/35';
    default:
      return 'bg-emerald-400/30';
  }
}

export function TimelinePreview({ timeline }: TimelinePreviewProps) {
  const [zoomIdx, setZoomIdx] = useState(0);
  const [selected, setSelected] = useState<SelectedItem>(() => {
    const firstClip = timeline.video_tracks[0]?.clips[0];
    if (firstClip) {
      return {
        kind: 'clip',
        clip: firstClip,
        trackName: timeline.video_tracks[0].name || 'V1',
        trackType: 'video',
      };
    }
    return null;
  });

  const zoom = ZOOM_LEVELS[zoomIdx];
  const duration = Math.max(
    timeline.duration_sec || 0,
    ...timeline.video_tracks.flatMap((t) => t.clips.map((c) => c.end_sec)),
    ...timeline.audio_tracks.flatMap((t) => t.clips.map((c) => c.end_sec)),
    ...timeline.captions.map((c) => c.end_sec),
    1
  );

  // Display video tracks top-down (V2 above V1) like a pro NLE
  const videoTracks: Track[] = useMemo(() => {
    const sorted = [...timeline.video_tracks].sort((a, b) => b.index - a.index);
    if (sorted.length === 0) {
      return [{ index: 1, name: 'V1', clips: [], transitions: [] }];
    }
    return sorted;
  }, [timeline.video_tracks]);

  const audioTracks: Track[] = useMemo(() => {
    const sorted = [...timeline.audio_tracks].sort((a, b) => a.index - b.index);
    if (sorted.length === 0) {
      return [{ index: 1, name: 'A1', clips: [], transitions: [] }];
    }
    return sorted;
  }, [timeline.audio_tracks]);

  const assetMap = useMemo(() => {
    const map = new Map<string, MediaAsset>();
    timeline.assets.forEach((a) => map.set(a.id, a));
    return map;
  }, [timeline.assets]);

  const totalClips =
    timeline.video_tracks.reduce((acc, t) => acc + t.clips.length, 0) +
    timeline.audio_tracks.reduce((acc, t) => acc + t.clips.length, 0);

  // Ruler ticks
  const ticks = useMemo(() => {
    const targetTicks = Math.max(6, Math.min(24, Math.round(10 * zoom)));
    const rawStep = duration / targetTicks;
    const niceSteps = [0.25, 0.5, 1, 2, 5, 10, 15, 30, 60];
    const step = niceSteps.find((s) => s >= rawStep) ?? Math.ceil(rawStep);
    const list: number[] = [];
    for (let t = 0; t <= duration + 0.001; t += step) {
      list.push(Number(t.toFixed(2)));
    }
    return list;
  }, [duration, zoom]);

  const pct = (sec: number) => `${Math.max(0, Math.min(100, (sec / duration) * 100))}%`;
  const widthPct = (start: number, end: number) =>
    `${Math.max(0.6, ((Math.max(end, start) - start) / duration) * 100)}%`;

  const selectedAsset =
    selected?.kind === 'clip' ? assetMap.get(selected.clip.asset_id) ?? null : null;

  return (
    <div className="rounded-xl bg-[#11141d] border border-[#23283a] overflow-hidden shadow-xl shadow-black/30">
      {/* Timeline Header */}
      <div className="px-4 py-3 border-b border-[#1f2434] bg-[#141824] flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <div className="w-7 h-7 rounded-lg bg-cyan-500/15 border border-cyan-500/30 flex items-center justify-center shrink-0">
            <Layers className="w-3.5 h-3.5 text-cyan-300" />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h3 className="text-xs font-semibold text-zinc-100 truncate">
                {timeline.name}
              </h3>
              <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-[#0c0e14] border border-[#252b3d] text-zinc-300">
                {timeline.width}×{timeline.height}
              </span>
              <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-[#0c0e14] border border-[#252b3d] text-zinc-300">
                {timeline.fps.toFixed(timeline.fps % 1 === 0 ? 0 : 2)} fps
              </span>
            </div>
            <div className="flex items-center gap-3 text-[10.5px] text-zinc-400 font-mono tabular-nums mt-0.5">
              <span>DUR {formatTimecode(duration, timeline.fps)}</span>
              <span>•</span>
              <span>{totalClips} clips</span>
              <span>•</span>
              <span>{timeline.markers.length} markers</span>
              <span>•</span>
              <span>{timeline.captions.length} captions</span>
            </div>
          </div>
        </div>

        {/* Zoom Controls */}
        <div className="flex items-center gap-1.5">
          <button
            onClick={() => setZoomIdx((i) => Math.max(0, i - 1))}
            disabled={zoomIdx === 0}
            title="Zoom Out"
            className="p-1.5 rounded bg-[#0e1119] hover:bg-[#1a1f2e] border border-[#262d42] text-zinc-300 disabled:opacity-40 cursor-pointer"
          >
            <ZoomOut className="w-3.5 h-3.5" />
          </button>
          <span className="text-[11px] font-mono text-zinc-300 w-10 text-center tabular-nums">
            {zoom}x
          </span>
          <button
            onClick={() => setZoomIdx((i) => Math.min(ZOOM_LEVELS.length - 1, i + 1))}
            disabled={zoomIdx === ZOOM_LEVELS.length - 1}
            title="Zoom In"
            className="p-1.5 rounded bg-[#0e1119] hover:bg-[#1a1f2e] border border-[#262d42] text-zinc-300 disabled:opacity-40 cursor-pointer"
          >
            <ZoomIn className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* Multi-Track Canvas */}
      <div className="flex overflow-hidden">
        {/* Track Labels Column */}
        <div className="w-[82px] shrink-0 bg-[#0d1018] border-r border-[#1f2434] select-none">
          {/* Ruler spacer */}
          <div className="h-7 border-b border-[#1f2434] px-2 flex items-center text-[9.5px] font-mono text-zinc-500 uppercase">
            TC
          </div>
          {/* Captions label */}
          <div className="h-9 border-b border-[#1b202e] px-2.5 flex items-center gap-1.5 text-[11px] font-mono font-medium text-amber-300">
            <Captions className="w-3 h-3 shrink-0" />
            <span>CC</span>
          </div>
          {/* Video track labels */}
          {videoTracks.map((track) => (
            <div
              key={`v-label-${track.index}-${track.name}`}
              className="h-11 border-b border-[#1b202e] px-2.5 flex items-center gap-1.5 text-[11px] font-mono font-medium text-cyan-300"
            >
              <Film className="w-3 h-3 shrink-0" />
              <span className="truncate">{track.name || `V${track.index}`}</span>
            </div>
          ))}
          {/* Audio track labels */}
          {audioTracks.map((track) => (
            <div
              key={`a-label-${track.index}-${track.name}`}
              className="h-10 border-b border-[#1b202e] last:border-b-0 px-2.5 flex items-center gap-1.5 text-[11px] font-mono font-medium text-emerald-300"
            >
              <Music2 className="w-3 h-3 shrink-0" />
              <span className="truncate">{track.name || `A${track.index}`}</span>
            </div>
          ))}
        </div>

        {/* Scrollable Tracks Area */}
        <div className="flex-1 overflow-x-auto bg-[#0b0d14]">
          <div
            className="relative"
            style={{ width: `${Math.max(100, zoom * 100)}%`, minWidth: '100%' }}
          >
            {/* Vertical Marker Guide Lines */}
            <div className="pointer-events-none absolute inset-0 top-7 z-10">
              {timeline.markers.map((marker, idx) => (
                <div
                  key={`line-${idx}-${marker.time_sec}`}
                  className={`absolute top-0 bottom-0 w-px ${markerLineClass(marker.color)}`}
                  style={{ left: pct(marker.time_sec) }}
                />
              ))}
            </div>

            {/* Time Ruler + Markers */}
            <div className="relative h-7 border-b border-[#1f2434] bg-[#0f121b]">
              {ticks.map((t) => (
                <div
                  key={`tick-${t}`}
                  className="absolute top-0 bottom-0 flex flex-col justify-between pointer-events-none"
                  style={{ left: pct(t) }}
                >
                  <span className="text-[9.5px] font-mono text-zinc-500 pl-1 pt-0.5 tabular-nums whitespace-nowrap">
                    {formatTimecode(t, timeline.fps)}
                  </span>
                  <div className="h-1.5 w-px bg-[#2b3248]" />
                </div>
              ))}

              {/* Marker Pins */}
              {timeline.markers.map((marker, idx) => {
                const isSelected =
                  selected?.kind === 'marker' && selected.marker === marker;
                return (
                  <button
                    key={`pin-${idx}-${marker.time_sec}`}
                    onClick={() => setSelected({ kind: 'marker', marker })}
                    title={`${marker.name} (${formatTimecode(marker.time_sec, timeline.fps)})${marker.comment ? ` — ${marker.comment}` : ''}`}
                    className={`absolute bottom-0.5 -translate-x-1/2 w-2.5 h-2.5 rotate-45 border z-20 cursor-pointer transition-transform hover:scale-125 ${markerColorClass(
                      marker.color
                    )} ${isSelected ? 'ring-2 ring-white scale-125' : ''}`}
                    style={{ left: pct(marker.time_sec) }}
                  />
                );
              })}
            </div>

            {/* Captions Track */}
            <div className="relative h-9 border-b border-[#1b202e] bg-[#0e1118]/70">
              {timeline.captions.length === 0 ? (
                <div className="h-full flex items-center px-3 text-[10px] text-zinc-600 italic">
                  No captions on track
                </div>
              ) : (
                timeline.captions.map((cue) => {
                  const isSel =
                    selected?.kind === 'caption' && selected.caption.index === cue.index;
                  return (
                    <button
                      key={`cap-${cue.index}`}
                      onClick={() => setSelected({ kind: 'caption', caption: cue })}
                      title={`${cue.text} (${cue.start_sec.toFixed(2)}s - ${cue.end_sec.toFixed(2)}s)`}
                      className={`absolute top-1.5 bottom-1.5 rounded px-1.5 text-left overflow-hidden border transition-all cursor-pointer ${
                        isSel
                          ? 'bg-amber-500/35 border-amber-300 text-amber-50 z-20 shadow-sm'
                          : 'bg-amber-500/18 border-amber-500/40 text-amber-100 hover:bg-amber-500/28 z-10'
                      }`}
                      style={{
                        left: pct(cue.start_sec),
                        width: widthPct(cue.start_sec, cue.end_sec),
                      }}
                    >
                      <span className="block text-[10px] font-medium truncate leading-tight">
                        {cue.text}
                      </span>
                    </button>
                  );
                })
              )}
            </div>

            {/* Video Tracks */}
            {videoTracks.map((track) => (
              <div
                key={`v-lane-${track.index}-${track.name}`}
                className="relative h-11 border-b border-[#1b202e] bg-[#0c0f17]"
              >
                {track.clips.map((clip, cIdx) => {
                  const isSel =
                    selected?.kind === 'clip' && selected.clip.id === clip.id;
                  const hasKeyframes =
                    (clip.motion?.scale_keyframes?.length ?? 0) > 0 ||
                    (clip.motion?.position_keyframes?.length ?? 0) > 0;
                  const isOverlay = track.index >= 2;
                  return (
                    <button
                      key={clip.id || `${track.index}-${cIdx}`}
                      onClick={() =>
                        setSelected({
                          kind: 'clip',
                          clip,
                          trackName: track.name || `V${track.index}`,
                          trackType: 'video',
                        })
                      }
                      onMouseEnter={() => {
                        if (!selected) {
                          setSelected({
                            kind: 'clip',
                            clip,
                            trackName: track.name || `V${track.index}`,
                            trackType: 'video',
                          });
                        }
                      }}
                      title={`${clip.name} • ${formatTimecode(clip.start_sec, timeline.fps)} → ${formatTimecode(clip.end_sec, timeline.fps)}`}
                      className={`absolute top-1.5 bottom-1.5 rounded-md px-2 text-left overflow-hidden border transition-all cursor-pointer flex flex-col justify-center ${
                        isSel
                          ? isOverlay
                            ? 'bg-violet-500/40 border-violet-300 text-white z-20 shadow-md shadow-violet-500/20'
                            : 'bg-cyan-500/35 border-cyan-300 text-white z-20 shadow-md shadow-cyan-500/20'
                          : isOverlay
                            ? 'bg-violet-500/20 border-violet-500/45 text-violet-100 hover:bg-violet-500/30 z-10'
                            : 'bg-cyan-500/18 border-cyan-500/40 text-cyan-100 hover:bg-cyan-500/28 z-10'
                      }`}
                      style={{
                        left: pct(clip.start_sec),
                        width: widthPct(clip.start_sec, clip.end_sec),
                      }}
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-[10.5px] font-medium truncate leading-tight">
                          {clip.name}
                        </span>
                        {hasKeyframes && (
                          <span
                            title="Has motion keyframes"
                            className="w-1.5 h-1.5 rotate-45 bg-amber-300 shrink-0"
                          />
                        )}
                      </div>
                      <span className="text-[9px] font-mono text-white/65 truncate tabular-nums">
                        {(clip.end_sec - clip.start_sec).toFixed(2)}s
                        {clip.speed !== 1 ? ` · ${clip.speed.toFixed(1)}x` : ''}
                      </span>
                    </button>
                  );
                })}

                {/* Transitions on track */}
                {track.transitions.map((tr, tIdx) => (
                  <div
                    key={`tr-${track.index}-${tIdx}`}
                    title={`Transition: ${tr.kind.replace(/_/g, ' ')} (${(tr.end_sec - tr.start_sec).toFixed(2)}s)`}
                    className="absolute top-2 bottom-2 bg-indigo-400/35 border border-indigo-300/70 rounded-xs z-30 pointer-events-none"
                    style={{
                      left: pct(tr.start_sec),
                      width: widthPct(tr.start_sec, tr.end_sec),
                    }}
                  />
                ))}
              </div>
            ))}

            {/* Audio Tracks */}
            {audioTracks.map((track) => (
              <div
                key={`a-lane-${track.index}-${track.name}`}
                className="relative h-10 border-b border-[#1b202e] last:border-b-0 bg-[#0b0e15]"
              >
                {track.clips.map((clip, cIdx) => {
                  const isSel =
                    selected?.kind === 'clip' && selected.clip.id === clip.id;
                  return (
                    <button
                      key={clip.id || `a-${track.index}-${cIdx}`}
                      onClick={() =>
                        setSelected({
                          kind: 'clip',
                          clip,
                          trackName: track.name || `A${track.index}`,
                          trackType: 'audio',
                        })
                      }
                      title={`${clip.name} • ${formatTimecode(clip.start_sec, timeline.fps)} → ${formatTimecode(clip.end_sec, timeline.fps)}`}
                      className={`absolute top-1.5 bottom-1.5 rounded-md px-2 text-left overflow-hidden border transition-all cursor-pointer flex items-center justify-between gap-1 ${
                        isSel
                          ? 'bg-emerald-500/35 border-emerald-300 text-white z-20 shadow-md shadow-emerald-500/15'
                          : 'bg-emerald-500/18 border-emerald-500/40 text-emerald-100 hover:bg-emerald-500/28 z-10'
                      }`}
                      style={{
                        left: pct(clip.start_sec),
                        width: widthPct(clip.start_sec, clip.end_sec),
                      }}
                    >
                      <span className="text-[10.5px] font-medium truncate">
                        {clip.name}
                      </span>
                      <span className="text-[9px] font-mono text-emerald-200/75 shrink-0 tabular-nums">
                        {clip.volume_db != null ? `${clip.volume_db}dB` : `${(clip.end_sec - clip.start_sec).toFixed(1)}s`}
                      </span>
                    </button>
                  );
                })}
              </div>
            ))}
          </div>
        </div>
      </div>

      {/* Clip / Caption / Marker Inspector */}
      <div className="border-t border-[#1f2434] bg-[#0e1119] px-4 py-3">
        {!selected ? (
          <div className="flex items-center gap-2 text-xs text-zinc-500">
            <SlidersHorizontal className="w-3.5 h-3.5" />
            <span>Click any clip, caption, or beat marker to inspect parameters & motion keyframes.</span>
          </div>
        ) : selected.kind === 'clip' ? (
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span
                  className={`text-[10px] font-mono px-1.5 py-0.5 rounded border ${
                    selected.trackType === 'video'
                      ? 'bg-cyan-500/15 border-cyan-500/35 text-cyan-300'
                      : 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                  }`}
                >
                  {selected.trackName}
                </span>
                <span className="text-xs font-semibold text-zinc-100">
                  {selected.clip.name}
                </span>
                {selected.clip.label && (
                  <span className="text-[10px] px-1.5 py-0.5 rounded bg-[#181d2b] text-zinc-300">
                    {selected.clip.label}
                  </span>
                )}
              </div>
              {selectedAsset && (
                <span className="text-[10.5px] font-mono text-zinc-400 truncate max-w-[300px]">
                  Asset: {selectedAsset.name}
                </span>
              )}
            </div>

            {/* Timing & Properties Grid */}
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11px]">
              <div className="rounded-lg bg-[#131722] border border-[#202638] px-2.5 py-1.5">
                <div className="text-[9.5px] uppercase tracking-wider text-zinc-500">
                  Timeline In / Out
                </div>
                <div className="font-mono text-zinc-200 tabular-nums mt-0.5">
                  {formatTimecode(selected.clip.start_sec, timeline.fps)} →{' '}
                  {formatTimecode(selected.clip.end_sec, timeline.fps)}
                </div>
              </div>

              <div className="rounded-lg bg-[#131722] border border-[#202638] px-2.5 py-1.5">
                <div className="text-[9.5px] uppercase tracking-wider text-zinc-500">
                  Source In / Out
                </div>
                <div className="font-mono text-zinc-200 tabular-nums mt-0.5">
                  {formatTimecode(selected.clip.source_in_sec, timeline.fps)} →{' '}
                  {formatTimecode(selected.clip.source_out_sec, timeline.fps)}
                </div>
              </div>

              <div className="rounded-lg bg-[#131722] border border-[#202638] px-2.5 py-1.5">
                <div className="text-[9.5px] uppercase tracking-wider text-zinc-500 flex items-center gap-1">
                  <Gauge className="w-2.5 h-2.5" /> Speed / Opacity
                </div>
                <div className="font-mono text-zinc-200 tabular-nums mt-0.5">
                  {(selected.clip.speed * 100).toFixed(0)}% ·{' '}
                  {selected.clip.opacity != null ? `${selected.clip.opacity}%` : '100%'}
                </div>
              </div>

              <div className="rounded-lg bg-[#131722] border border-[#202638] px-2.5 py-1.5">
                <div className="text-[9.5px] uppercase tracking-wider text-zinc-500 flex items-center gap-1">
                  <Move className="w-2.5 h-2.5" /> Transform
                </div>
                <div className="font-mono text-zinc-200 tabular-nums mt-0.5">
                  {selected.clip.motion
                    ? `S ${selected.clip.motion.scale.toFixed(0)}% · R ${selected.clip.motion.rotation.toFixed(0)}°`
                    : 'Native 100%'}
                </div>
              </div>
            </div>

            {/* Motion Keyframes */}
            {selected.clip.motion &&
              (selected.clip.motion.scale_keyframes.length > 0 ||
                selected.clip.motion.position_keyframes.length > 0) && (
                <div className="rounded-lg bg-[#131722] border border-[#202638] px-3 py-2 space-y-1.5">
                  <div className="text-[10px] font-semibold uppercase tracking-wider text-amber-300">
                    Motion Keyframes
                  </div>
                  {selected.clip.motion.scale_keyframes.length > 0 && (
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-[10px] text-zinc-400 mr-1">Scale:</span>
                      {selected.clip.motion.scale_keyframes.map((kf, i) => (
                        <span
                          key={`skf-${i}`}
                          className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-amber-500/12 border border-amber-500/30 text-amber-200 tabular-nums"
                        >
                          @{kf.time_sec.toFixed(2)}s → {kf.value.toFixed(1)}%
                        </span>
                      ))}
                    </div>
                  )}
                  {selected.clip.motion.position_keyframes.length > 0 && (
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-[10px] text-zinc-400 mr-1">Position:</span>
                      {selected.clip.motion.position_keyframes.map((kf, i) => (
                        <span
                          key={`pkf-${i}`}
                          className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-indigo-500/12 border border-indigo-500/30 text-indigo-200 tabular-nums"
                        >
                          @{kf.time_sec.toFixed(2)}s → ({kf.x.toFixed(2)}, {kf.y.toFixed(2)})
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              )}

            {selected.clip.notes && (
              <p className="text-[11px] text-zinc-400 italic">
                Note: {selected.clip.notes}
              </p>
            )}
          </div>
        ) : selected.kind === 'caption' ? (
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2 min-w-0">
              <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-amber-500/15 border border-amber-500/35 text-amber-300">
                Caption #{selected.caption.index}
              </span>
              <span className="text-zinc-100 font-medium">
                &ldquo;{selected.caption.text}&rdquo;
              </span>
            </div>
            <span className="text-[11px] font-mono text-zinc-400 tabular-nums">
              {formatTimecode(selected.caption.start_sec, timeline.fps)} →{' '}
              {formatTimecode(selected.caption.end_sec, timeline.fps)}
            </span>
          </div>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2">
              <Flag className="w-3.5 h-3.5 text-fuchsia-400" />
              <span className="font-semibold text-zinc-100">{selected.marker.name}</span>
              {selected.marker.comment && (
                <span className="text-zinc-400">— {selected.marker.comment}</span>
              )}
            </div>
            <span className="text-[11px] font-mono text-zinc-400 tabular-nums">
              @{formatTimecode(selected.marker.time_sec, timeline.fps)}
            </span>
          </div>
        )}
      </div>
    </div>
  );
}
