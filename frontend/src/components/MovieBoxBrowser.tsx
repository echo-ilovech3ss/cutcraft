import { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertCircle,
  Check,
  ChevronLeft,
  Clapperboard,
  Film,
  Loader2,
  Plus,
  Scissors,
  Search,
  Sparkles,
  Star,
  Subtitles,
  Tv,
  X,
} from 'lucide-react';
import { api } from '../api';
import type { MbMode, MbShelf, MbStreams, MbTitle, MbTitleDetails } from '../types';

interface MovieBoxBrowserProps {
  open: boolean;
  onClose: () => void;
  /** Called after a title was queued into the inbox. */
  onAdded: () => void;
}

function friendly(err: unknown) {
  const msg = err instanceof Error ? err.message : String(err);
  if (/exhausted|403|407/i.test(msg)) {
    return 'MovieBox is rate-limiting requests right now. Give it a minute and try again.';
  }
  return msg.replace(/^MovieBox:\s*/, '');
}

function fmtRuntime(sec?: number | null) {
  if (!sec) return null;
  const m = Math.round(sec / 60);
  return m >= 60 ? `${Math.floor(m / 60)}h ${m % 60}m` : `${m}m`;
}

function fmtSize(bytes?: number | null) {
  if (!bytes) return '';
  return bytes > 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

function parseClock(v: string): number {
  const parts = v.trim().split(':').map((p) => Number(p));
  if (parts.some((n) => Number.isNaN(n))) return 0;
  return parts.reduce((acc, n) => acc * 60 + n, 0);
}

function Poster({ t, className = '' }: { t: Pick<MbTitle, 'title' | 'cover'>; className?: string }) {
  const [failed, setFailed] = useState(false);
  if (!t.cover || failed) {
    const initials = t.title
      .replace(/\[.*?\]/g, '')
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0])
      .join('');
    return (
      <div className={`mb-poster-fallback flex items-center justify-center ${className}`}>
        <span className="text-[20px] font-semibold text-[#ecebe7]/80">{initials}</span>
      </div>
    );
  }
  return (
    <img
      src={t.cover}
      alt=""
      loading="lazy"
      onError={() => setFailed(true)}
      className={`object-cover bg-[#1a1b1f] ${className}`}
    />
  );
}

function TitleCard({ t, active, onOpen }: { t: MbTitle; active: boolean; onOpen: () => void }) {
  return (
    <button
      onClick={onOpen}
      className={`group text-left shrink-0 w-[132px] cursor-pointer focus:outline-none`}
      title={t.title}
    >
      <div
        className={`relative aspect-[2/3] rounded-lg overflow-hidden border transition-all duration-200 ${
          active
            ? 'border-[#f0a81c] shadow-[0_0_0_3px_rgba(240,168,28,0.18)]'
            : 'border-[#26282d] group-hover:border-[#4a4e57] group-hover:-translate-y-1 group-hover:shadow-[0_12px_28px_-12px_rgba(0,0,0,0.9)]'
        }`}
      >
        <Poster t={t} className="w-full h-full" />
        <div className="absolute inset-x-0 bottom-0 h-1/2 bg-gradient-to-t from-black/80 to-transparent opacity-0 group-hover:opacity-100 transition-opacity" />
        <span className="absolute top-1.5 left-1.5 px-1.5 py-[1px] rounded bg-black/65 backdrop-blur text-[9px] font-semibold tracking-wide uppercase text-[#ecebe7]">
          {t.kind === 'series' ? 'Series' : 'Movie'}
        </span>
        {t.rating && (
          <span className="absolute top-1.5 right-1.5 px-1 py-[1px] rounded bg-black/65 backdrop-blur text-[9.5px] font-mono text-[#ffd98a] flex items-center gap-0.5">
            <Star className="w-2.5 h-2.5 fill-current" />
            {t.rating}
          </span>
        )}
        {!t.has_resource && (
          <span className="absolute inset-0 bg-black/60 flex items-center justify-center text-[10px] text-[#a2a5ad]">
            No streams
          </span>
        )}
      </div>
      <p className="mt-1.5 text-[11.5px] font-medium text-[#ecebe7] leading-tight line-clamp-2">{t.title}</p>
      <p className="text-[10px] text-[#6b6f78] truncate">{[t.year, t.genre?.split(',')[0]].filter(Boolean).join(' · ')}</p>
    </button>
  );
}

function Shelf({ shelf, activeId, onOpen }: { shelf: MbShelf; activeId?: string; onOpen: (t: MbTitle) => void }) {
  return (
    <section className="mb-6">
      <h3 className="px-5 mb-2.5 text-[13px] font-semibold text-[#ecebe7] tracking-tight">{shelf.title}</h3>
      <div className="flex gap-3 overflow-x-auto px-5 pb-2 mb-shelf">
        {shelf.items.map((t) => (
          <TitleCard key={t.id} t={t} active={t.id === activeId} onOpen={() => onOpen(t)} />
        ))}
      </div>
    </section>
  );
}

const MODES: { id: MbMode; label: string; hint: string; icon: typeof Sparkles }[] = [
  { id: 'highlights', label: 'Highlights', hint: 'Short moments sampled across the whole title — the best edit fuel, fast to grab', icon: Sparkles },
  { id: 'range', label: 'Clip', hint: 'One exact section, e.g. a fight scene', icon: Scissors },
  { id: 'full', label: 'Full', hint: 'The entire file (large, slow)', icon: Film },
];

function DetailPanel({
  base,
  onBack,
  onAdded,
}: {
  base: MbTitle;
  onBack: () => void;
  onAdded: () => void;
}) {
  const [details, setDetails] = useState<MbTitleDetails | null>(null);
  const [subjectId, setSubjectId] = useState(base.id);
  const [season, setSeason] = useState(0);
  const [episode, setEpisode] = useState(0);
  const [streams, setStreams] = useState<MbStreams | null>(null);
  const [streamsLoading, setStreamsLoading] = useState(false);
  const [streamUrl, setStreamUrl] = useState<string>('');
  const [subLang, setSubLang] = useState<string>('en');
  const [mode, setMode] = useState<MbMode>('highlights');
  const [clips, setClips] = useState(12);
  const [start, setStart] = useState('10:00');
  const [length, setLength] = useState(60);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [added, setAdded] = useState(false);

  // Load details; switch to the original-audio / English dub when one exists.
  useEffect(() => {
    let live = true;
    setDetails(null);
    setError(null);
    setStreams(null);
    setAdded(false);
    api
      .mbTitle(base.id)
      .then((d) => {
        if (!live) return;
        setDetails(d);
        const preferred =
          d.dubs.find((x) => x.original) ?? d.dubs.find((x) => /english/i.test(x.name));
        setSubjectId(preferred && preferred.id !== d.id ? preferred.id : d.id);
        if (d.kind === 'series' && d.seasons.length) {
          setSeason(d.seasons[0].season);
          setEpisode(d.seasons[0].episodes[0] ?? 1);
        } else {
          setSeason(0);
          setEpisode(0);
        }
      })
      .catch((e) => live && setError(friendly(e)));
    return () => {
      live = false;
    };
  }, [base.id]);

  // Resolve streams for the current pick.
  useEffect(() => {
    if (!details) return;
    let live = true;
    setStreamsLoading(true);
    setStreams(null);
    setStreamUrl('');
    setError(null);
    setAdded(false);
    api
      .mbStreams(subjectId, season, episode)
      .then((s) => live && setStreams(s))
      .catch((e) => live && setError(friendly(e)))
      .finally(() => live && setStreamsLoading(false));
    return () => {
      live = false;
    };
  }, [details, subjectId, season, episode]);

  const seasonObj = details?.seasons.find((s) => s.season === season);
  const title = details?.title ?? base.title;
  const runtime = fmtRuntime(details?.duration_sec ?? base.duration_sec);
  const autoStream = useMemo(() => {
    const list = streams?.streams ?? [];
    return (
      list.filter((s) => s.format === 'mp4' && (s.resolution ?? 720) <= 1080).sort((a, b) => (b.resolution ?? 0) - (a.resolution ?? 0))[0] ??
      list[0]
    );
  }, [streams]);

  const add = async () => {
    setAdding(true);
    setError(null);
    try {
      const label =
        details?.kind === 'series' && season > 0
          ? title.replace(/\s+S\d+(-S\d+)?$/i, '')
          : title;
      await api.mbUse({
        id: subjectId,
        season,
        episode,
        title: label,
        cover_url: details?.cover ?? base.cover,
        mode,
        clips: mode === 'highlights' ? clips : undefined,
        start_sec: mode === 'range' ? parseClock(start) : undefined,
        duration_sec: mode === 'range' ? length : undefined,
        stream_url: streamUrl || undefined,
        subtitle_lang: subLang,
      });
      setAdded(true);
      onAdded();
    } catch (e) {
      setError(friendly(e));
    } finally {
      setAdding(false);
    }
  };

  return (
    <aside className="w-[400px] shrink-0 border-l border-[#24262b] bg-[#111215] flex flex-col min-h-0 mb-slide-in">
      <div className="relative h-[170px] shrink-0 overflow-hidden">
        {(details?.backdrop ?? base.backdrop ?? details?.cover ?? base.cover) && (
          <img
            src={details?.backdrop ?? base.backdrop ?? details?.cover ?? base.cover ?? ''}
            alt=""
            className="absolute inset-0 w-full h-full object-cover scale-110 blur-[1px] opacity-70"
          />
        )}
        <div className="absolute inset-0 bg-gradient-to-t from-[#111215] via-[#111215]/70 to-[#111215]/10" />
        <button
          onClick={onBack}
          className="absolute top-3 left-3 h-7 px-2 rounded-md bg-black/50 backdrop-blur text-[11px] text-[#ecebe7] flex items-center gap-1 hover:bg-black/70 cursor-pointer"
        >
          <ChevronLeft className="w-3.5 h-3.5" /> Back
        </button>
        <div className="absolute bottom-0 inset-x-0 px-4 pb-3 flex gap-3 items-end">
          <Poster t={{ title, cover: details?.cover ?? base.cover }} className="w-[68px] aspect-[2/3] rounded-md border border-white/10 shrink-0" />
          <div className="min-w-0 pb-0.5">
            <h2 className="text-[17px] font-semibold text-white leading-tight line-clamp-2">{title}</h2>
            <p className="text-[11px] text-[#a2a5ad] mt-0.5 truncate">
              {[details?.year ?? base.year, runtime, (details?.genre ?? base.genre)?.split(',').slice(0, 2).join(', ')]
                .filter(Boolean)
                .join(' · ')}
            </p>
            {(details?.rating ?? base.rating) && (
              <p className="text-[11px] text-[#ffd98a] flex items-center gap-1 mt-0.5">
                <Star className="w-3 h-3 fill-current" /> {details?.rating ?? base.rating} IMDb
              </p>
            )}
          </div>
        </div>
      </div>

      <div className="flex-1 min-h-0 overflow-y-auto px-4 pb-4 space-y-4">
        {details?.description && (
          <p className="text-[11.5px] text-[#8d9099] leading-relaxed line-clamp-3">{details.description}</p>
        )}

        {!details && !error && (
          <div className="space-y-2 pt-2">
            {[0, 1, 2].map((i) => (
              <div key={i} className="h-8 rounded-md mb-skeleton" />
            ))}
          </div>
        )}

        {details && details.dubs.length > 1 && (
          <div>
            <p className="mb-label">Audio</p>
            <div className="flex flex-wrap gap-1.5">
              {details.dubs.map((d) => (
                <button
                  key={d.id}
                  onClick={() => setSubjectId(d.id)}
                  className={`mb-chip ${subjectId === d.id ? 'mb-chip-on' : ''}`}
                >
                  {d.original ? 'Original' : d.name.replace(/\s*dub$/i, '')}
                </button>
              ))}
            </div>
          </div>
        )}

        {details?.kind === 'series' && details.seasons.length > 0 && (
          <div>
            <p className="mb-label">Episode</p>
            <div className="flex gap-1 overflow-x-auto pb-1.5 mb-1">
              {details.seasons.map((s) => (
                <button
                  key={s.season}
                  onClick={() => {
                    setSeason(s.season);
                    setEpisode(s.episodes[0] ?? 1);
                  }}
                  className={`mb-chip shrink-0 ${season === s.season ? 'mb-chip-on' : ''}`}
                >
                  Season {s.season}
                </button>
              ))}
            </div>
            <div className="grid grid-cols-8 gap-1 max-h-[104px] overflow-y-auto pr-0.5">
              {seasonObj?.episodes.map((e) => (
                <button
                  key={e}
                  onClick={() => setEpisode(e)}
                  className={`h-7 rounded-md text-[11px] font-mono cursor-pointer transition-colors ${
                    episode === e
                      ? 'bg-[#f0a81c] text-[#141517] font-semibold'
                      : 'bg-[#1b1c20] text-[#a2a5ad] hover:bg-[#25272c] hover:text-[#ecebe7]'
                  }`}
                >
                  {e}
                </button>
              ))}
            </div>
          </div>
        )}

        {details && (
          <div>
            <p className="mb-label">Grab</p>
            <div className="grid grid-cols-3 gap-1 p-1 rounded-lg bg-[#0c0d0f] border border-[#22242a]">
              {MODES.map((m) => (
                <button
                  key={m.id}
                  onClick={() => setMode(m.id)}
                  title={m.hint}
                  className={`h-8 rounded-md text-[11.5px] font-medium flex items-center justify-center gap-1.5 cursor-pointer transition-all ${
                    mode === m.id ? 'bg-[#22242a] text-[#ffd98a] shadow-sm' : 'text-[#8d9099] hover:text-[#ecebe7]'
                  }`}
                >
                  <m.icon className="w-3.5 h-3.5" />
                  {m.label}
                </button>
              ))}
            </div>
            <p className="text-[10.5px] text-[#6b6f78] mt-1.5 leading-snug">{MODES.find((m) => m.id === mode)?.hint}</p>
            {mode === 'highlights' && (
              <label className="flex items-center gap-3 mt-2.5 text-[11px] text-[#a2a5ad]">
                <span className="w-16 shrink-0">{clips} moments</span>
                <input
                  type="range"
                  min={6}
                  max={24}
                  value={clips}
                  onChange={(e) => setClips(Number(e.target.value))}
                  className="flex-1 accent-[#f0a81c]"
                />
                <span className="font-mono text-[#6b6f78] w-12 text-right">~{Math.round((clips * 12) / 60 * 10) / 10}m</span>
              </label>
            )}
            {mode === 'range' && (
              <div className="grid grid-cols-2 gap-2 mt-2.5">
                <label className="text-[10.5px] text-[#8d9099]">
                  Start (h:mm:ss)
                  <input value={start} onChange={(e) => setStart(e.target.value)} className="mb-input mt-1 font-mono" />
                </label>
                <label className="text-[10.5px] text-[#8d9099]">
                  Length (sec)
                  <input
                    type="number"
                    min={5}
                    max={1800}
                    value={length}
                    onChange={(e) => setLength(Number(e.target.value))}
                    className="mb-input mt-1 font-mono"
                  />
                </label>
              </div>
            )}
          </div>
        )}

        {details && (
          <div>
            <p className="mb-label">Quality</p>
            {streamsLoading ? (
              <div className="flex items-center gap-2 text-[11px] text-[#8d9099] h-8">
                <Loader2 className="w-3.5 h-3.5 animate-spin text-[#f0a81c]" /> Finding streams…
              </div>
            ) : streams ? (
              <div className="flex flex-wrap gap-1.5">
                <button onClick={() => setStreamUrl('')} className={`mb-chip ${streamUrl === '' ? 'mb-chip-on' : ''}`}>
                  Auto{autoStream ? ` · ${autoStream.resolution ?? ''}p` : ''}
                </button>
                {streams.streams.map((s) => (
                  <button
                    key={s.url}
                    onClick={() => setStreamUrl(s.url)}
                    title={s.format === 'dash' ? 'Adaptive stream' : s.codec ?? ''}
                    className={`mb-chip ${streamUrl === s.url ? 'mb-chip-on' : ''}`}
                  >
                    {s.resolution ? `${s.resolution}p` : 'Auto'}
                    <span className="opacity-60 ml-1">
                      {s.format === 'dash' ? 'adaptive' : fmtSize(s.size_bytes) || s.codec}
                    </span>
                  </button>
                ))}
              </div>
            ) : null}
          </div>
        )}

        {streams && (
          <div>
            <p className="mb-label flex items-center gap-1">
              <Subtitles className="w-3 h-3" /> Subtitles
              <span className="normal-case tracking-normal text-[#5b5f68] font-normal ml-1">(used for hook captions)</span>
            </p>
            <select value={subLang} onChange={(e) => setSubLang(e.target.value)} className="mb-input">
              <option value="none">None</option>
              {streams.subtitles.length === 0 && <option value="en">English (if available)</option>}
              {streams.subtitles.map((s) => (
                <option key={s.url} value={s.lang || s.name}>
                  {s.name}
                </option>
              ))}
            </select>
          </div>
        )}

        {error && (
          <div className="flex gap-2 items-start rounded-lg border border-[#ff5e57]/30 bg-[#ff5e57]/[0.07] px-3 py-2 text-[11px] text-[#ffb4b0]">
            <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-[1px]" />
            <span>{error}</span>
          </div>
        )}
      </div>

      <div className="shrink-0 p-4 pt-3 border-t border-[#22242a] bg-[#111215]">
        <button
          onClick={add}
          disabled={!streams || adding || added}
          className={`w-full h-10 rounded-lg text-[13px] font-semibold flex items-center justify-center gap-2 transition-all cursor-pointer disabled:cursor-default ${
            added
              ? 'bg-[#5dd39e]/15 text-[#5dd39e] border border-[#5dd39e]/40'
              : 'bg-[#f0a81c] hover:bg-[#ffc04d] text-[#141517] disabled:opacity-40'
          }`}
        >
          {adding ? (
            <Loader2 className="w-4 h-4 animate-spin" />
          ) : added ? (
            <>
              <Check className="w-4 h-4" /> Grabbing — it lands in your Inbox
            </>
          ) : (
            <>
              <Plus className="w-4 h-4" />
              {details?.kind === 'series' && season > 0
                ? `Add S${String(season).padStart(2, '0')}E${String(episode).padStart(2, '0')} to edit`
                : 'Add to edit'}
            </>
          )}
        </button>
        {added && (
          <p className="text-[10.5px] text-[#6b6f78] text-center mt-1.5">
            It auto-attaches when ready. Add more titles to mix sources.
          </p>
        )}
      </div>
    </aside>
  );
}

export function MovieBoxBrowser({ open, onClose, onAdded }: MovieBoxBrowserProps) {
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<MbTitle[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [shelves, setShelves] = useState<MbShelf[] | null>(null);
  const [homeError, setHomeError] = useState<string | null>(null);
  const [selected, setSelected] = useState<MbTitle | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    inputRef.current?.focus();
    if (shelves) return;
    setHomeError(null);
    api
      .mbHome()
      .then(setShelves)
      .catch((e) => setHomeError(friendly(e)));
  }, [open, shelves]);

  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) {
      setResults(null);
      return;
    }
    let live = true;
    setSearching(true);
    const t = window.setTimeout(() => {
      api
        .mbSearch(q)
        .then((r) => live && setResults(r))
        .catch((e) => {
          if (live) {
            setResults([]);
            setHomeError(friendly(e));
          }
        })
        .finally(() => live && setSearching(false));
    }, 380);
    return () => {
      live = false;
      window.clearTimeout(t);
    };
  }, [query]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') (selected ? setSelected(null) : onClose());
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, selected, onClose]);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-5 cc-fade-in" onMouseDown={onClose}>
      <div
        onMouseDown={(e) => e.stopPropagation()}
        className="w-full max-w-[1280px] h-full max-h-[860px] rounded-2xl overflow-hidden border border-[#2a2c31] bg-[#141517] shadow-[0_40px_120px_-30px_rgba(0,0,0,0.95)] flex flex-col"
      >
        <header className="shrink-0 h-14 px-5 flex items-center gap-4 border-b border-[#24262b] bg-[#16171a]">
          <div className="flex items-center gap-2 shrink-0">
            <span className="w-7 h-7 rounded-lg bg-gradient-to-br from-[#f0a81c] to-[#e2552b] flex items-center justify-center">
              <Clapperboard className="w-4 h-4 text-[#141517]" />
            </span>
            <div className="leading-none">
              <p className="text-[13px] font-semibold text-[#ecebe7]">MovieBox</p>
              <p className="text-[10px] text-[#6b6f78] mt-0.5">Movies & shows as edit sources</p>
            </div>
          </div>
          <div className="flex-1 max-w-[560px] relative">
            <Search className="w-4 h-4 text-[#6b6f78] absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              ref={inputRef}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search movies, series, anime…"
              className="w-full h-9 pl-9 pr-9 rounded-lg bg-[#0e0f11] border border-[#2a2c31] focus:border-[#f0a81c]/70 text-[13px] text-[#ecebe7] placeholder-[#5b5f68] focus:outline-none transition-colors"
            />
            {searching && <Loader2 className="w-4 h-4 text-[#f0a81c] animate-spin absolute right-3 top-1/2 -translate-y-1/2" />}
          </div>
          <button
            onClick={onClose}
            className="ml-auto p-2 rounded-lg text-[#8d9099] hover:text-[#ecebe7] hover:bg-[#22242a] cursor-pointer"
            title="Close (Esc)"
          >
            <X className="w-4 h-4" />
          </button>
        </header>

        <div className="flex-1 min-h-0 flex">
          <div className="flex-1 min-w-0 overflow-y-auto pt-5">
            {homeError && (
              <div className="mx-5 mb-4 flex gap-2 items-center rounded-lg border border-[#ff5e57]/30 bg-[#ff5e57]/[0.07] px-3 py-2 text-[11.5px] text-[#ffb4b0]">
                <AlertCircle className="w-4 h-4 shrink-0" />
                <span className="flex-1">{homeError}</span>
                <button
                  onClick={() => {
                    setHomeError(null);
                    setShelves(null);
                  }}
                  className="px-2 h-6 rounded bg-[#ff5e57]/15 hover:bg-[#ff5e57]/25 text-[11px] cursor-pointer"
                >
                  Retry
                </button>
              </div>
            )}

            {results !== null ? (
              <div className="px-5 pb-6">
                <p className="text-[12px] text-[#8d9099] mb-3">
                  {searching ? 'Searching…' : `${results.length} result${results.length === 1 ? '' : 's'} for “${query.trim()}”`}
                </p>
                <div className="grid gap-x-3 gap-y-5" style={{ gridTemplateColumns: 'repeat(auto-fill, minmax(132px, 1fr))' }}>
                  {results.map((t) => (
                    <TitleCard key={t.id} t={t} active={selected?.id === t.id} onOpen={() => setSelected(t)} />
                  ))}
                </div>
                {!searching && results.length === 0 && (
                  <div className="py-16 text-center text-[12px] text-[#6b6f78]">Nothing found — try the original title.</div>
                )}
              </div>
            ) : shelves ? (
              shelves.map((s) => <Shelf key={s.title} shelf={s} activeId={selected?.id} onOpen={setSelected} />)
            ) : !homeError ? (
              <div className="px-5 space-y-6">
                {[0, 1, 2].map((r) => (
                  <div key={r}>
                    <div className="h-4 w-40 rounded mb-skeleton mb-3" />
                    <div className="flex gap-3">
                      {Array.from({ length: 8 }).map((_, i) => (
                        <div key={i} className="w-[132px] aspect-[2/3] shrink-0 rounded-lg mb-skeleton" />
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="py-24 flex flex-col items-center text-center text-[#6b6f78]">
                <Tv className="w-8 h-8 mb-3 text-[#3a3d44]" />
                <p className="text-[12px]">Search above to find something to edit.</p>
              </div>
            )}
          </div>

          {selected && <DetailPanel key={selected.id} base={selected} onBack={() => setSelected(null)} onAdded={onAdded} />}
        </div>
      </div>
    </div>
  );
}
