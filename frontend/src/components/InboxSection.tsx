import { useState } from 'react';
import { Inbox, Plus, Check, Trash2, AlertCircle, Link2, Loader2, Clapperboard } from 'lucide-react';
import { api } from '../api';
import type { LibraryItem, VideoProbe } from '../types';

interface InboxSectionProps {
  items: LibraryItem[];
  attachedFiles: VideoProbe[];
  onAttach: (probe: VideoProbe) => void;
  onDetach: (path: string) => void;
  onChanged: () => void;
  onOpenMovieBox: () => void;
}

function fmtDur(sec: number) {
  const m = Math.floor(sec / 60);
  const s = Math.round(sec % 60);
  return m >= 60 ? `${Math.floor(m / 60)}h${String(m % 60).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
}

export function InboxSection({ items, attachedFiles, onAttach, onDetach, onChanged, onOpenMovieBox }: InboxSectionProps) {
  const [linkOpen, setLinkOpen] = useState(false);
  const [link, setLink] = useState('');
  const [busy, setBusy] = useState(false);
  const attached = new Set(attachedFiles.map((f) => f.path));

  const submitLink = async () => {
    const u = link.trim();
    if (!u) return;
    setBusy(true);
    try {
      await api.ingestUrl(u);
      setLink('');
      setLinkOpen(false);
      onChanged();
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="p-2.5">
      <div className="flex items-center justify-between mb-2 px-1">
        <span className="text-[11px] font-medium text-[#a2a5ad] flex items-center gap-1.5">
          <Inbox className="w-3 h-3" />
          Inbox ({items.length})
        </span>
        <div className="flex items-center gap-0.5">
          <button
            onClick={onOpenMovieBox}
            title="Browse MovieBox movies & shows"
            className="px-1.5 py-0.5 rounded-[3px] text-[11px] text-[#f0a81c] hover:bg-[#f0a81c]/12 flex items-center gap-1 cursor-pointer"
          >
            <Clapperboard className="w-3 h-3" />
            <span>MovieBox</span>
          </button>
          <button
            onClick={() => setLinkOpen((v) => !v)}
            title="Grab a clip from a link (stream URL, YouTube, Instagram…)"
            className="p-1 rounded-[3px] text-[#8d9099] hover:text-[#f0a81c] hover:bg-[#f0a81c]/12 flex items-center cursor-pointer"
          >
            <Link2 className="w-3 h-3" />
          </button>
        </div>
      </div>

      {linkOpen && (
        <div className="mb-2 flex gap-1 cc-fade-in">
          <input
            autoFocus
            value={link}
            onChange={(e) => setLink(e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && submitLink()}
            placeholder="https://…"
            className="flex-1 min-w-0 h-7 px-2 rounded-md bg-[#0f1012] border border-[#2a2c31] focus:border-[#f0a81c] text-[11px] text-[#ecebe7] placeholder-[#5b5f68] focus:outline-none"
          />
          <button
            onClick={submitLink}
            disabled={busy}
            className="h-7 px-2 rounded-md bg-[#f0a81c] text-[#141517] text-[11px] font-semibold cursor-pointer disabled:opacity-50"
          >
            {busy ? <Loader2 className="w-3 h-3 animate-spin" /> : 'Grab'}
          </button>
        </div>
      )}

      {items.length === 0 ? (
        <button
          onClick={onOpenMovieBox}
          className="group w-full text-left rounded-lg border border-dashed border-[#2a2c31] hover:border-[#f0a81c]/50 hover:bg-[#f0a81c]/[0.04] px-2.5 py-3 text-[11px] leading-relaxed text-[#6b6f78] cursor-pointer transition-colors"
        >
          <div className="flex items-center gap-1.5 text-[#a2a5ad] group-hover:text-[#ffd98a] mb-1">
            <Clapperboard className="w-3.5 h-3.5 text-[#f0a81c]" />
            <span className="font-medium">Browse MovieBox</span>
          </div>
          Search any movie or show, pick an episode and grab highlights or an exact clip. It lands here, ready to edit.
        </button>
      ) : (
        <div className="space-y-1.5">
          {items.map((it) => {
            const isAttached = !!it.path && attached.has(it.path);
            const se =
              it.season != null && it.episode != null
                ? `S${String(it.season).padStart(2, '0')}E${String(it.episode).padStart(2, '0')}`
                : null;
            return (
              <div
                key={it.id}
                className={`group relative rounded-lg overflow-hidden border transition-colors ${
                  isAttached ? 'border-[#f0a81c]/60 bg-[#f0a81c]/[0.06]' : 'border-[#2a2c31] bg-[#131417] hover:border-[#3a3d44]'
                }`}
              >
                <div className="flex gap-2 p-1.5">
                  <div className="w-14 aspect-video shrink-0 rounded-md bg-[#0b0b0d] overflow-hidden relative">
                    {it.status === 'ready' && it.thumb_path ? (
                      <img src={api.libraryThumbUrl(it.id)} alt="" className="w-full h-full object-cover" />
                    ) : it.cover_url ? (
                      <img src={it.cover_url} alt="" className="w-full h-full object-cover opacity-60" />
                    ) : (
                      <div className="w-full h-full flex items-center justify-center">
                        {it.status === 'failed' ? (
                          <AlertCircle className="w-3.5 h-3.5 text-[#ff5e57]" />
                        ) : (
                          <Loader2 className="w-3.5 h-3.5 text-[#f0a81c] animate-spin" />
                        )}
                      </div>
                    )}
                    {it.probe && (
                      <span className="absolute bottom-0 right-0 px-1 bg-black/75 text-[9px] font-mono text-[#ecebe7]">
                        {fmtDur(it.probe.duration_sec)}
                      </span>
                    )}
                  </div>
                  <div className="min-w-0 flex-1">
                    <p className="text-[11.5px] font-medium text-[#ecebe7] truncate" title={it.title}>
                      {it.title}
                    </p>
                    <p className="text-[10px] text-[#6b6f78] truncate">
                      {[se, it.provider, it.source.startsWith('moviebox') ? null : it.source].filter(Boolean).join(' · ')}
                    </p>
                    {it.status === 'ready' ? (
                      <div className="flex items-center gap-1 mt-1">
                        <button
                          onClick={() => (isAttached ? onDetach(it.path!) : it.probe && onAttach(it.probe))}
                          className={`h-5 px-1.5 rounded text-[10px] font-semibold flex items-center gap-0.5 cursor-pointer ${
                            isAttached
                              ? 'bg-[#f0a81c] text-[#141517]'
                              : 'bg-[#22252a] text-[#ecebe7] hover:bg-[#2c3037] border border-[#33363c]'
                          }`}
                        >
                          {isAttached ? <Check className="w-2.5 h-2.5" /> : <Plus className="w-2.5 h-2.5" />}
                          {isAttached ? 'In edit' : 'Use'}
                        </button>
                        {it.subtitle_path && <span className="text-[9.5px] text-[#5dd39e]">+subs</span>}
                      </div>
                    ) : it.status === 'failed' ? (
                      <p className="text-[10px] text-[#ff8f8a] truncate mt-0.5" title={it.error ?? ''}>
                        {it.error ?? 'Failed'}
                      </p>
                    ) : (
                      <div className="mt-1.5 h-1 rounded-full bg-[#24262b] overflow-hidden">
                        {it.progress_pct > 0 ? (
                          <div className="h-full cc-progress rounded-full" style={{ width: `${Math.max(4, it.progress_pct)}%` }} />
                        ) : (
                          <div className="h-full w-full cc-progress-indeterminate" />
                        )}
                      </div>
                    )}
                  </div>
                </div>
                <button
                  onClick={async () => {
                    await api.deleteLibraryItem(it.id);
                    if (it.path) onDetach(it.path);
                    onChanged();
                  }}
                  title="Remove from inbox"
                  className="absolute top-1 right-1 p-1 rounded opacity-0 group-hover:opacity-100 text-[#6b6f78] hover:text-[#ff8f8a] hover:bg-black/40 cursor-pointer transition-opacity"
                >
                  <Trash2 className="w-3 h-3" />
                </button>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
