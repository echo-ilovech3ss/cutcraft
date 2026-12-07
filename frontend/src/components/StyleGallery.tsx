import { Check } from 'lucide-react';
import type { EditStyle } from '../types';

/** Fallback catalogue so the gallery renders before /api/styles answers. */
export const FALLBACK_STYLES: EditStyle[] = [
  {
    id: 'velocity',
    label: 'Phonk Velocity',
    tagline: 'Fast speed ramps, PiP zoom portals, radial zoom-blur & whip snaps',
    framing: 'fill',
    framing_label: 'Full 9:16 face-tracked',
    grade_summary: 'Teal-slate shadows · halation glow · high contrast',
    pace_summary: '1.3s buildup → 0.5–0.8s rapid ramps & PiP bursts',
    caption_style_label: 'Rapid center pop words + animated accent glow',
    swatch: ['#0d1620', '#274056', '#ff453a'],
    pre_shot_sec: 1.3,
    post_shot_sec: 0.65,
    drop_ratio: 0.34,
    target_sec: 16,
    ramps: true,
  },
  {
    id: 'cinematic',
    label: 'Cinema Hook',
    tagline: '21:9 bars, word-pop captions, inset reaction cards & mirror whips',
    framing: 'cinema_bars',
    framing_label: '21:9 cinema bars on #000',
    grade_summary: 'Warm highlights · deep teal shadows · 35mm grain',
    pace_summary: '1.6s tension build → 0.85s beat-locked hits & card pops',
    caption_style_label: 'Word-by-word pop pill (never covers faces)',
    swatch: ['#0a151b', '#c9854c', '#ffc478'],
    pre_shot_sec: 1.6,
    post_shot_sec: 0.85,
    drop_ratio: 0.36,
    target_sec: 20,
    ramps: true,
  },
  {
    id: 'dark_psych',
    label: 'Dark Psych / Sigma',
    tagline: '#000 canvas, red+white top title, word-pop quotes & zoom-blur dips',
    framing: 'dark_box',
    framing_label: 'Centered 4:3 dark frame on #000',
    grade_summary: 'Dark vignette · crushed shadows · B&W drop shift',
    pace_summary: '1.4s → 0.95s hypnotic cuts · dips & inset cards',
    caption_style_label: 'White + crimson serif title & word-pop quotes',
    swatch: ['#050507', '#1e1f26', '#e62e2d'],
    pre_shot_sec: 1.4,
    post_shot_sec: 0.95,
    drop_ratio: 0.35,
    target_sec: 20,
    ramps: false,
  },
  {
    id: 'anime',
    label: 'AMV Impact',
    tagline: 'B&W impact frames, PiP portals, chroma hits & rapid beat cuts',
    framing: 'fill',
    framing_label: 'Full 9:16 action crop',
    grade_summary: 'Vibrant saturation · neon glow · 2-frame B&W impact',
    pace_summary: '0.85s tension → 0.45s rapid beat & impact cuts',
    caption_style_label: 'Rapid cyan-glow kinetic impact phrases',
    swatch: ['#0c152e', '#78dcff', '#ff6ad5'],
    pre_shot_sec: 0.85,
    post_shot_sec: 0.45,
    drop_ratio: 0.32,
    target_sec: 15,
    ramps: true,
  },
  {
    id: 'smooth',
    label: 'Smooth Flow',
    tagline: 'Chained PiP portals, mirror whips, zoom-blur & fluid spins',
    framing: 'fill',
    framing_label: 'Full 9:16 seamless crop',
    grade_summary: 'Clean filmic warmth · heavy motion blur',
    pace_summary: '1.4s glide → 0.70s fluid match-flow transitions',
    caption_style_label: 'Word-by-word clean kinetic reveal',
    swatch: ['#1d1610', '#305248', '#ffcc66'],
    pre_shot_sec: 1.4,
    post_shot_sec: 0.7,
    drop_ratio: 0.3,
    target_sec: 16,
    ramps: false,
  },
  {
    id: 'aesthetic',
    label: 'Sad / Aesthetic',
    tagline: 'Dreamy halation, blur-fit, soft PiP portals & word-pop lyrics',
    framing: 'blur_fit',
    framing_label: 'Widescreen over soft blurred backdrop',
    grade_summary: 'Lifted pastel blacks · dreamy bloom · 35mm grain',
    pace_summary: '2.0s holds → 1.15s glowing dissolves & soft PiP',
    caption_style_label: 'Soft serif word-by-word lyric pill',
    swatch: ['#1d1624', '#705d82', '#ffb6c1'],
    pre_shot_sec: 2.0,
    post_shot_sec: 1.15,
    drop_ratio: 0.35,
    target_sec: 18,
    ramps: false,
  },
  {
    id: 'hype',
    label: 'Hype / Sports',
    tagline: 'Every-beat zoom punches, PiP bursts, RGB split & flash strobes',
    framing: 'fill',
    framing_label: 'Full 9:16 dynamic crop',
    grade_summary: 'Punchy contrast · vivid color · RGB split',
    pace_summary: '0.85s build → 0.45s high-energy beat punches',
    caption_style_label: 'Rapid yellow IMPACT pop words',
    swatch: ['#1f0c06', '#7a1d32', '#ffe600'],
    pre_shot_sec: 0.85,
    post_shot_sec: 0.45,
    drop_ratio: 0.3,
    target_sec: 15,
    ramps: false,
  },
  {
    id: 'horror',
    label: 'Horror Dread',
    tagline: 'Crushed blacks, mirror-whip stings, zoom-blur & drop shatter',
    framing: 'cinema_bars',
    framing_label: '21:9 dark bars + heavy vignette',
    grade_summary: 'Desaturated cold rust/teal · deep crushed shadows',
    pace_summary: '1.8s eerie hold → 0.50s strobe & glitch shatter',
    caption_style_label: 'Atmospheric crimson hook (optional warning)',
    swatch: ['#050607', '#232a28', '#dc1e1e'],
    pre_shot_sec: 1.8,
    post_shot_sec: 0.5,
    drop_ratio: 0.42,
    target_sec: 16,
    ramps: false,
  },
  {
    id: 'story',
    label: 'Story / POV',
    tagline: 'Fast-changing animated cuts, floating inset cards & rapid pop captions',
    framing: 'fill',
    framing_label: 'Full 9:16 portrait crop',
    grade_summary: 'Natural vivid contrast · spring camera life',
    pace_summary: '1.2s hook → 0.75s animated cuts & popup cards',
    caption_style_label: 'Rapid glowing center pop-phrases + premise tag',
    swatch: ['#121622', '#35496e', '#b078ff'],
    pre_shot_sec: 1.2,
    post_shot_sec: 0.75,
    drop_ratio: 0.35,
    target_sec: 20,
    ramps: false,
  },
  {
    id: 'meme',
    label: 'Meme / Brainrot',
    tagline: 'Chaotic pop-in cards, PiP zooms, tilt snaps & rapid IMPACT pops',
    framing: 'fill',
    framing_label: 'Full 9:16 punch crop',
    grade_summary: 'High saturation · sharp contrast · zero dead air',
    pace_summary: '0.75s → 0.42s chaotic punches & card pop-ins',
    caption_style_label: 'Rapid yellow IMPACT pop words',
    swatch: ['#112109', '#3b5c1c', '#ffff00'],
    pre_shot_sec: 0.75,
    post_shot_sec: 0.42,
    drop_ratio: 0.25,
    target_sec: 12,
    ramps: false,
  },
];

const SHORT_FRAMING_BADGE: Record<string, string> = {
  fill: '9:16 Full',
  cinema_bars: '21:9 Bars',
  dark_box: '#000 4:3',
  blur_fit: 'Blur-Fit',
};

export function StylePreview({ id, className = '' }: { id: string; className?: string }) {
  return (
    <div className={`pv pv-${id} ${className}`} aria-hidden>
      <i />
      <b />
    </div>
  );
}

interface StyleGalleryProps {
  styles: EditStyle[];
  selected: string | null;
  onSelect: (id: string | null) => void;
  compact?: boolean;
}

export function StyleGallery({ styles, selected, onSelect, compact = false }: StyleGalleryProps) {
  const list = styles.length ? styles : FALLBACK_STYLES;

  if (compact) {
    return (
      <div className="flex gap-1.5 overflow-x-auto pb-1 -mx-0.5 px-0.5">
        {list.map((s) => {
          const active = selected === s.id;
          return (
            <button
              key={s.id}
              onClick={() => onSelect(active ? null : s.id)}
              title={`${s.label}: ${s.framing_label} · ${s.pace_summary}`}
              className={`shrink-0 flex items-center gap-1.5 h-7 pl-1 pr-2.5 rounded-full border text-[11px] cursor-pointer transition-all ${
                active
                  ? 'bg-[#f0a81c]/15 border-[#f0a81c]/70 text-[#ffd98a]'
                  : 'bg-[#1c1d21] border-[#2a2c31] text-[#a2a5ad] hover:text-[#ecebe7] hover:border-[#3a3d44]'
              }`}
            >
              <StylePreview id={s.id} className="w-3.5 h-5 !rounded-[4px]" />
              <span className="font-medium whitespace-nowrap">{s.label}</span>
            </button>
          );
        })}
      </div>
    );
  }

  return (
    <div className="grid grid-cols-2 sm:grid-cols-2 lg:grid-cols-3 gap-2.5">
      {list.map((s) => {
        const active = selected === s.id;
        return (
          <button
            key={s.id}
            onClick={() => onSelect(active ? null : s.id)}
            className={`group relative text-left rounded-xl p-2.5 flex gap-2.5 items-stretch cursor-pointer transition-all duration-200 ${
              active ? 'cc-surface cc-glow' : 'cc-surface hover:-translate-y-0.5 hover:border-[#3a3d44]'
            }`}
          >
            <StylePreview id={s.id} className="w-[44px] aspect-[9/16] shrink-0 border border-white/10" />
            <div className="min-w-0 flex-1 flex flex-col justify-between py-0.5">
              <div>
                <div className="flex items-center justify-between gap-1">
                  <span className={`text-[12.5px] font-semibold truncate ${active ? 'text-[#ffd98a]' : 'text-[#ecebe7]'}`}>
                    {s.label}
                  </span>
                  {active ? (
                    <Check className="w-3.5 h-3.5 text-[#f0a81c] shrink-0" />
                  ) : (
                    <span className="text-[9px] font-mono px-1 py-0.5 rounded bg-black/35 text-[#8d9099] shrink-0">
                      {SHORT_FRAMING_BADGE[s.framing] ?? '9:16'}
                    </span>
                  )}
                </div>
                <p className="text-[10.5px] leading-snug text-[#93979f] mt-0.5 line-clamp-2">{s.tagline}</p>
              </div>
              <div className="flex items-center justify-between gap-1.5 mt-1.5 pt-1 border-t border-white/5">
                <span className="text-[9.5px] font-mono text-[#767a84] truncate">
                  {s.target_sec}s · {s.ramps ? 'ramps' : 'beat-cut'}
                </span>
                <span className="flex items-center gap-0.5 shrink-0">
                  {(s.swatch ?? []).map((hex, i) => (
                    <span
                      key={i}
                      className="w-2 h-2 rounded-full border border-white/15"
                      style={{ backgroundColor: hex }}
                    />
                  ))}
                </span>
              </div>
            </div>
          </button>
        );
      })}
    </div>
  );
}
