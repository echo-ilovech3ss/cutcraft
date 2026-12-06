import { useState } from 'react';
import { ZoomIn, ZoomOut, Maximize2 } from 'lucide-react';
import { formatTimecode } from '../api';
import type { SelectedTimelineItem, TimelineIR } from '../types';

interface TimelineDeckProps {
  timeline: TimelineIR | null;
  playheadSec: number;
  selected: SelectedTimelineItem | null;
  onSeek: (sec: number) => void;
  onSelect: (item: SelectedTimelineItem) => void;
}

export function TimelineDeck({
  timeline,
  playheadSec,
  selected,
  onSeek,
  onSelect,
}: TimelineDeckProps) {
  const [zoom, setZoom] = useState(1);

  const duration = Math.max(timeline?.duration_sec ?? 30, 1);
  const fps = timeline?.fps ?? 30;
  const pxPerSec = 26 * zoom;
  const trackWidthPx = Math.max(Math.round(duration * pxPerSec), 900);

  const handleRulerClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!timeline) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const x = Math.max(0, e.clientX - rect.left);
    const sec = Math.min(duration, x / pxPerSec);
    onSeek(sec);
  };

  // Build ruler tick interval cleanly based on zoom
  const tickStep = zoom >= 2 ? 1 : zoom >= 1 ? 5 : 10;
  const ticks: number[] = [];
  for (let t = 0; t <= duration; t += tickStep) {
    ticks.push(t);
  }

  const videoTracks = timeline
    ? [...timeline.video_tracks].sort((a, b) => b.index - a.index)
    : [];
  const audioTracks = timeline?.audio_tracks ?? [];
  const captions = timeline?.captions ?? [];
  const markers = timeline?.markers ?? [];

  const playheadX = Math.min(playheadSec * pxPerSec, trackWidthPx);

  return (
    <section className="h-[228px] shrink-0 bg-[#141517] border-t border-[#2B2E33] flex flex-col select-none">
      {/* Timeline Toolbar */}
      <div className="h-8 shrink-0 bg-[#181A1D] border-b border-[#2B2E33] px-3 flex items-center justify-between text-xs">
        <div className="flex items-center gap-3">
          <span className="font-medium text-[#E8E6E1]">Timeline</span>
          {timeline ? (
            <span className="font-mono text-[11px] text-[#93979F] tabular-nums">
              {timeline.video_tracks.reduce((a, t) => a + t.clips.length, 0)} video clips ·{' '}
              {timeline.markers.length} markers · {timeline.captions.length} captions
            </span>
          ) : (
            <span className="text-[11px] text-[#666B73]">
              Tracks populate automatically when a skill runs
            </span>
          )}
        </div>

        <div className="flex items-center gap-1">
          <button
            onClick={() => setZoom((z) => Math.max(0.4, +(z - 0.3).toFixed(2)))}
            title="Zoom out"
            className="w-6 h-6 rounded-[2px] hover:bg-[#25282D] flex items-center justify-center text-[#93979F] cursor-pointer"
          >
            <ZoomOut className="w-3.5 h-3.5" />
          </button>
          <span className="font-mono text-[11px] text-[#93979F] w-10 text-center tabular-nums">
            {Math.round(zoom * 100)}%
          </span>
          <button
            onClick={() => setZoom((z) => Math.min(4, +(z + 0.3).toFixed(2)))}
            title="Zoom in"
            className="w-6 h-6 rounded-[2px] hover:bg-[#25282D] flex items-center justify-center text-[#93979F] cursor-pointer"
          >
            <ZoomIn className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => setZoom(1)}
            title="Reset zoom"
            className="w-6 h-6 rounded-[2px] hover:bg-[#25282D] flex items-center justify-center text-[#93979F] cursor-pointer"
          >
            <Maximize2 className="w-3 h-3" />
          </button>
        </div>
      </div>

      {/* Scrollable Track Grid */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Fixed Left Track Headers */}
        <div className="w-[104px] shrink-0 bg-[#181A1D] border-r border-[#2B2E33] flex flex-col">
          <div className="h-6 border-b border-[#2B2E33] px-2.5 flex items-center font-mono text-[10px] text-[#666B73]">
            TC
          </div>
          <div className="flex-1 overflow-hidden">
            {timeline ? (
              <>
                {captions.length > 0 && (
                  <div className="h-8 border-b border-[#2B2E33] px-2.5 flex items-center justify-between text-[11px]">
                    <span className="font-mono font-medium text-[#D2A354]">TXT</span>
                    <span className="text-[10px] text-[#666B73]">Cap</span>
                  </div>
                )}
                {videoTracks.map((vt) => (
                  <div
                    key={`hdr-v-${vt.index}`}
                    className="h-10 border-b border-[#2B2E33] px-2.5 flex items-center justify-between text-[11px]"
                  >
                    <span className="font-mono font-medium text-[#7EB1CE]">
                      V{vt.index}
                    </span>
                    <span className="text-[10px] text-[#666B73] truncate max-w-[48px]">
                      Video
                    </span>
                  </div>
                ))}
                {audioTracks.map((at) => (
                  <div
                    key={`hdr-a-${at.index}`}
                    className="h-10 border-b border-[#2B2E33] px-2.5 flex items-center justify-between text-[11px]"
                  >
                    <span className="font-mono font-medium text-[#72B88E]">
                      A{at.index}
                    </span>
                    <span className="text-[10px] text-[#666B73]">Stereo</span>
                  </div>
                ))}
              </>
            ) : (
              <>
                <div className="h-10 border-b border-[#2B2E33] px-2.5 flex items-center font-mono text-[11px] text-[#666B73]">
                  V2
                </div>
                <div className="h-10 border-b border-[#2B2E33] px-2.5 flex items-center font-mono text-[11px] text-[#666B73]">
                  V1
                </div>
                <div className="h-10 border-b border-[#2B2E33] px-2.5 flex items-center font-mono text-[11px] text-[#666B73]">
                  A1
                </div>
              </>
            )}
          </div>
        </div>

        {/* Horizontally Scrollable Lanes */}
        <div className="flex-1 overflow-x-auto overflow-y-auto relative bg-[#121315]">
          <div className="relative min-h-full" style={{ width: `${trackWidthPx}px` }}>
            {/* Timecode Ruler + Markers */}
            <div
              onClick={handleRulerClick}
              className="h-6 border-b border-[#2B2E33] bg-[#181A1D] relative cursor-ew-resize"
            >
              {ticks.map((t) => (
                <div
                  key={t}
                  style={{ left: `${t * pxPerSec}px` }}
                  className="absolute top-0 bottom-0 border-l border-[#2B2E33] pl-1 flex items-center font-mono text-[10px] text-[#666B73] tabular-nums pointer-events-none"
                >
                  {formatTimecode(t, fps).slice(3, 8)}
                </div>
              ))}

              {/* Beat & Shot Markers */}
              {markers.map((m, idx) => (
                <button
                  key={`${m.name}-${idx}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    onSeek(m.time_sec);
                    onSelect({ kind: 'marker', marker: m });
                  }}
                  title={`${m.name}: ${m.comment}`}
                  style={{ left: `${m.time_sec * pxPerSec}px` }}
                  className={`absolute bottom-0 w-1.5 h-2.5 -translate-x-1/2 cursor-pointer ${
                    m.color === 'magenta' ? 'bg-[#E5A00D]' : 'bg-[#5DC284]'
                  }`}
                />
              ))}
            </div>

            {/* Track Lanes */}
            {timeline ? (
              <div>
                {/* Caption Lane */}
                {captions.length > 0 && (
                  <div className="h-8 border-b border-[#22252A] relative">
                    {captions.map((c) => {
                      const left = c.start_sec * pxPerSec;
                      const width = Math.max((c.end_sec - c.start_sec) * pxPerSec - 2, 18);
                      const isSel =
                        selected?.kind === 'caption' && selected.caption.index === c.index;
                      return (
                        <button
                          key={c.index}
                          onClick={() => {
                            onSeek(c.start_sec);
                            onSelect({ kind: 'caption', caption: c });
                          }}
                          style={{ left: `${left}px`, width: `${width}px` }}
                          className={`absolute top-1 bottom-1 rounded-[2px] px-1.5 text-left truncate text-[10.5px] cursor-pointer border ${
                            isSel
                              ? 'bg-[#A87932] border-[#E5A00D] text-[#141517] font-medium'
                              : 'bg-[#A87932]/30 border-[#A87932]/60 text-[#E8DFC8] hover:bg-[#A87932]/45'
                          }`}
                        >
                          {c.text}
                        </button>
                      );
                    })}
                  </div>
                )}

                {/* Video Lanes */}
                {videoTracks.map((vt) => (
                  <div
                    key={`lane-v-${vt.index}`}
                    className="h-10 border-b border-[#22252A] relative"
                  >
                    {vt.clips.map((clip) => {
                      const left = clip.start_sec * pxPerSec;
                      const width = Math.max((clip.end_sec - clip.start_sec) * pxPerSec - 1, 14);
                      const isSel =
                        selected?.kind === 'clip' && selected.clip.id === clip.id;
                      const hasKf =
                        (clip.motion?.scale_keyframes?.length ?? 0) > 0 ||
                        (clip.motion?.position_keyframes?.length ?? 0) > 0;
                      const baseColor =
                        vt.index >= 2
                          ? 'bg-[#7A5C8F]/45 border-[#9574AD]/70'
                          : 'bg-[#3B6E8C]/45 border-[#568CAE]/70';

                      return (
                        <button
                          key={clip.id}
                          onClick={() => {
                            onSeek(clip.start_sec);
                            onSelect({ kind: 'clip', trackName: vt.name, clip });
                          }}
                          style={{ left: `${left}px`, width: `${width}px` }}
                          className={`absolute top-1 bottom-1 rounded-[2px] px-1.5 flex flex-col justify-center text-left overflow-hidden cursor-pointer border transition-colors ${
                            isSel
                              ? 'bg-[#3B6E8C]/85 border-[#E5A00D] text-white z-10'
                              : `${baseColor} text-[#E8E6E1] hover:brightness-115`
                          }`}
                        >
                          <div className="flex items-center gap-1 min-w-0">
                            <span className="text-[11px] font-medium truncate">
                              {clip.name}
                            </span>
                            {hasKf && (
                              <span
                                title="Motion keyframes"
                                className="w-1.5 h-1.5 rotate-45 bg-[#E5A00D] shrink-0"
                              />
                            )}
                          </div>
                          <span className="font-mono text-[9.5px] text-[#C8D4DC]/80 tabular-nums truncate">
                            {(clip.end_sec - clip.start_sec).toFixed(2)}s
                          </span>
                        </button>
                      );
                    })}

                    {/* Transition Indicators */}
                    {vt.transitions.map((tr, i) => (
                      <div
                        key={`tr-${i}`}
                        title={tr.kind}
                        style={{
                          left: `${tr.start_sec * pxPerSec}px`,
                          width: `${Math.max((tr.end_sec - tr.start_sec) * pxPerSec, 8)}px`,
                        }}
                        className="absolute top-1 bottom-1 bg-[#E5A00D]/35 border-x border-[#E5A00D] pointer-events-none z-10"
                      />
                    ))}
                  </div>
                ))}

                {/* Audio Lanes */}
                {audioTracks.map((at) => (
                  <div
                    key={`lane-a-${at.index}`}
                    className="h-10 border-b border-[#22252A] relative"
                  >
                    {at.clips.map((clip) => {
                      const left = clip.start_sec * pxPerSec;
                      const width = Math.max((clip.end_sec - clip.start_sec) * pxPerSec - 1, 20);
                      const isSel =
                        selected?.kind === 'clip' && selected.clip.id === clip.id;
                      return (
                        <button
                          key={clip.id}
                          onClick={() => {
                            onSeek(clip.start_sec);
                            onSelect({ kind: 'clip', trackName: at.name, clip });
                          }}
                          style={{ left: `${left}px`, width: `${width}px` }}
                          className={`absolute top-1 bottom-1 rounded-[2px] px-2 flex items-center text-left overflow-hidden cursor-pointer border audio-wave-pattern ${
                            isSel
                              ? 'bg-[#3F7D58]/80 border-[#E5A00D] text-white'
                              : 'bg-[#3F7D58]/35 border-[#569B71]/60 text-[#D4ECDD]'
                          }`}
                        >
                          <span className="text-[11px] font-medium truncate bg-[#141517]/65 px-1 rounded-[2px]">
                            {clip.name}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                ))}
              </div>
            ) : (
              <div>
                <div className="h-10 border-b border-[#1E2024]" />
                <div className="h-10 border-b border-[#1E2024]" />
                <div className="h-10 border-b border-[#1E2024]" />
              </div>
            )}

            {/* Timecode Amber Playhead */}
            {timeline && (
              <div
                style={{ left: `${playheadX}px` }}
                className="absolute top-0 bottom-0 w-px bg-[#E5A00D] pointer-events-none z-20"
              >
                <div className="w-2.5 h-2.5 -ml-[4.5px] bg-[#E5A00D] [clip-path:polygon(0_0,100%_0,50%_100%)]" />
              </div>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
