import { useRef, useState } from 'react';
import { AlertTriangle, Clapperboard, Link2, Loader2, ShieldCheck, Upload, X } from 'lucide-react';
import { api } from '../api';
import type { DnaPreview, ReferenceRecord, ReferenceStatus } from '../types';

interface ReferenceSlotProps {
  reference: ReferenceRecord | null;
  /** True while a link or file is being registered, before the backend returns a record. */
  registering: boolean;
  error: string | null;
  onAttachUrl: (url: string) => void;
  onAttachFile: (file: File) => void;
  onRemove: () => void;
}

const STAGE_LABEL: Record<ReferenceStatus, string> = {
  queued: 'Queued',
  downloading: 'Downloading the reference',
  analyzing: 'Detecting cuts and measuring motion',
  ready: 'Ready',
  failed: 'Failed',
};

function fmtSec(sec: number): string {
  if (!Number.isFinite(sec)) return '0s';
  if (sec >= 60) {
    const m = Math.floor(sec / 60);
    const s = Math.round(sec - m * 60);
    return `${m}:${String(s).padStart(2, '0')}`;
  }
  return `${sec.toFixed(sec >= 10 ? 0 : 1)}s`;
}

function fmtShot(sec: number): string {
  return `${sec.toFixed(2)}s`;
}

function Stat({ label, value, hint }: { label: string; value: string; hint?: string }) {
  return (
    <div className="min-w-0" title={hint}>
      <div className="text-[9px] uppercase tracking-wide text-[#6b6f78]">{label}</div>
      <div className="font-mono text-[11.5px] text-[#ecebe7] tabular-nums truncate">{value}</div>
    </div>
  );
}

/** One bar per shot. Width follows shot length and height follows motion energy. */
function ShotBars({ preview }: { preview: DnaPreview }) {
  if (preview.shots.length === 0) return null;
  return (
    <div>
      <div
        className="flex items-end gap-px h-9 rounded bg-black/30 border border-white/5 px-1 pt-1 pb-0.5"
        role="img"
        aria-label={`${preview.shot_count} shots, bar height is motion energy, bar width is shot length`}
      >
        {preview.shots.map((shot, i) => {
          const len = Math.max(0.05, shot.end_sec - shot.start_sec);
          const height = 12 + Math.round(Math.min(1, Math.max(0, shot.energy)) * 88);
          return (
            <div
              key={i}
              className="rounded-[1px] bg-[#f0a81c]/80 hover:bg-[#ffd98a] min-w-[1px]"
              style={{ flexGrow: len, flexBasis: 0, height: `${height}%` }}
              title={`Shot ${i + 1}: ${fmtShot(shot.start_sec)} to ${fmtShot(shot.end_sec)}, ${shot.motion.replace(/_/g, ' ')}`}
            />
          );
        })}
      </div>
      <div className="mt-0.5 flex justify-between text-[9px] text-[#6b6f78]">
        <span>0s</span>
        <span>Shot length and motion energy</span>
        <span>{fmtSec(preview.duration_sec)}</span>
      </div>
    </div>
  );
}

function ReadyCard({ reference, onRemove }: { reference: ReferenceRecord; onRemove: () => void }) {
  const preview = reference.preview;
  const label = reference.title?.trim() || reference.source_url || reference.path?.split('/').pop() || 'Reference';
  const [stripFailed, setStripFailed] = useState(false);
  return (
    <div className="rounded-xl border border-[#f0a81c]/35 bg-[#16181c] p-2.5 space-y-2 text-[11px] cc-fade-in">
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0">
          <Clapperboard className="w-3.5 h-3.5 text-[#f0a81c] shrink-0" />
          <span className="font-semibold text-[#ecebe7] truncate" title={label}>
            {label}
          </span>
          <span
            className="px-1.5 py-0.5 rounded bg-[#22252b] text-[9.5px] font-mono text-[#ffd98a] shrink-0"
            title="Cut pacing and motion only. Effects, text and sound are measured by the full deconstructor."
          >
            preview
          </span>
        </div>
        <button
          onClick={onRemove}
          className="text-[#6b6f78] hover:text-white cursor-pointer shrink-0"
          title="Remove the reference"
          aria-label="Remove the reference"
        >
          <X className="w-3.5 h-3.5" />
        </button>
      </div>

      {reference.strip_path && !stripFailed && (
        <img
          src={api.referenceStripUrl(reference.id)}
          alt="Keyframes sampled across the reference"
          onError={() => setStripFailed(true)}
          className="w-full h-14 object-cover rounded border border-white/5 bg-black"
        />
      )}

      {preview && (
        <>
          <div className="grid grid-cols-4 gap-x-2 gap-y-1.5">
            <Stat label="Length" value={fmtSec(preview.duration_sec)} />
            <Stat label="Frame" value={`${preview.aspect}${preview.letterboxed ? ' bars' : ''}`} hint={`${preview.width}x${preview.height}`} />
            <Stat label="Rate" value={`${Math.round(preview.fps)} fps`} />
            <Stat
              label="Tempo"
              value={preview.bpm ? `${Math.round(preview.bpm)} bpm` : preview.has_audio ? 'unclear' : 'no audio'}
              hint={preview.beat_count ? `${preview.beat_count} beats detected` : undefined}
            />
            <Stat label="Shots" value={String(preview.shot_count)} />
            <Stat label="Cuts per sec" value={preview.cuts_per_sec.toFixed(2)} />
            <Stat label="Median shot" value={fmtShot(preview.median_shot_sec)} hint={`Mean ${fmtShot(preview.mean_shot_sec)}`} />
            <Stat
              label="Range"
              value={`${preview.shortest_shot_sec.toFixed(1)}-${preview.longest_shot_sec.toFixed(1)}s`}
              hint="Shortest and longest shot"
            />
          </div>
          <ShotBars preview={preview} />
        </>
      )}

      <div className="flex items-start gap-1.5 border-t border-white/5 pt-1.5 text-[10.5px] text-[#9ea2ab] leading-snug">
        <ShieldCheck className="w-3 h-3 text-[#6fcf97] shrink-0 mt-0.5" />
        <span>
          CutCraft copies how this video is edited. Its footage, audio and branding stay out of your result.
        </span>
      </div>
      {reference.creator_branding.length > 0 && (
        <div className="flex flex-wrap items-center gap-1">
          <span className="text-[9.5px] text-[#6b6f78]">Never reproduced</span>
          {reference.creator_branding.map((b) => (
            <span
              key={b}
              className="px-1.5 py-0.5 rounded bg-black/35 border border-white/5 font-mono text-[9.5px] text-[#93979f]"
            >
              {b}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

export function ReferenceSlot({
  reference,
  registering,
  error,
  onAttachUrl,
  onAttachFile,
  onRemove,
}: ReferenceSlotProps) {
  const [url, setUrl] = useState('');
  const fileRef = useRef<HTMLInputElement>(null);

  const submitUrl = () => {
    const trimmed = url.trim();
    if (!trimmed) return;
    onAttachUrl(trimmed);
    setUrl('');
  };

  if (reference?.status === 'ready') {
    return <ReadyCard reference={reference} onRemove={onRemove} />;
  }

  if (reference?.status === 'failed') {
    return (
      <div className="rounded-lg border border-[#e5484d]/40 bg-[#1b1416] p-2 text-[11px] space-y-1 cc-fade-in">
        <div className="flex items-start justify-between gap-2">
          <div className="flex items-center gap-1.5 text-[#ff8a8e] min-w-0">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            <span className="font-semibold">The reference could not be analyzed</span>
          </div>
          <button
            onClick={onRemove}
            className="text-[#6b6f78] hover:text-white cursor-pointer shrink-0"
            aria-label="Remove the reference"
            title="Remove the reference"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
        {reference.error && <p className="text-[10.5px] text-[#c9a3a5] leading-snug break-words">{reference.error}</p>}
      </div>
    );
  }

  if (reference || registering) {
    const stage = reference ? STAGE_LABEL[reference.status] : 'Registering the reference';
    return (
      <div className="rounded-lg border border-[#2B2E33] bg-[#16181c] p-2 flex items-center gap-2 text-[11px] cc-fade-in">
        <Loader2 className="w-3.5 h-3.5 text-[#f0a81c] animate-spin shrink-0" />
        <div className="min-w-0 flex-1">
          <div className="text-[#ecebe7]">{stage}</div>
          {reference?.stage_detail && (
            <div className="text-[10px] text-[#8d9099] truncate">{reference.stage_detail}</div>
          )}
        </div>
        {reference && (
          <button
            onClick={onRemove}
            className="text-[#6b6f78] hover:text-white cursor-pointer shrink-0"
            aria-label="Cancel and remove the reference"
            title="Remove the reference"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="space-y-1">
      <input
        ref={fileRef}
        type="file"
        accept="video/*"
        className="hidden"
        onChange={(e) => {
          const file = e.target.files?.[0];
          if (file) onAttachFile(file);
          e.target.value = '';
        }}
      />
      <div className="flex items-center gap-1.5">
        <label className="flex-1 min-w-0 flex items-center gap-1.5 h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33] focus-within:border-[#E5A00D]">
          <Clapperboard className="w-3 h-3 text-[#8d9099] shrink-0" />
          <input
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                submitUrl();
              }
            }}
            placeholder="Reference video link (optional)"
            className="flex-1 min-w-0 bg-transparent text-[11px] text-[#E8E6E1] placeholder-[#5b5f68] focus:outline-none"
            aria-label="Reference video link"
          />
        </label>
        <button
          onClick={submitUrl}
          disabled={!url.trim()}
          className="h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33] text-[#b4b7bf] hover:text-white hover:border-[#E5A00D] disabled:opacity-40 disabled:hover:border-[#2B2E33] disabled:hover:text-[#b4b7bf] cursor-pointer flex items-center gap-1 text-[10.5px]"
          title="Use this link as the reference"
        >
          <Link2 className="w-3 h-3" />
          Add
        </button>
        <button
          onClick={() => fileRef.current?.click()}
          className="h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33] text-[#b4b7bf] hover:text-white hover:border-[#E5A00D] cursor-pointer flex items-center gap-1 text-[10.5px]"
          title="Upload a reference video file"
        >
          <Upload className="w-3 h-3" />
          File
        </button>
      </div>
      {error && <p className="text-[10.5px] text-[#ff8a8e] leading-snug break-words">{error}</p>}
    </div>
  );
}
