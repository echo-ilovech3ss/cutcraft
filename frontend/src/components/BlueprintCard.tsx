import { useState } from 'react';
import {
  Check,
  Film,
  Music2,
  Sliders,
  Sparkles,
  Type,
  Zap,
  Send,
} from 'lucide-react';
import type { DirectorQuestion, EditBlueprint, EditStyle } from '../types';

export function BlueprintCard({
  blueprint,
  compact = false,
}: {
  blueprint: EditBlueprint;
  compact?: boolean;
}) {
  return (
    <div className="rounded-xl border border-[#f0a81c]/35 bg-[#16181c] p-2.5 space-y-2 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0">
          <Sparkles className="w-3.5 h-3.5 text-[#f0a81c] shrink-0" />
          <span className="font-semibold text-[#ecebe7] truncate">
            {blueprint.style_label}
          </span>
          <span className="px-1.5 py-0.5 rounded bg-[#22252b] text-[9.5px] font-mono text-[#ffd98a] shrink-0">
            {Math.round(blueprint.duration_sec)}s · 60fps{blueprint.animation_level ? ` · ${blueprint.animation_level}` : ''}
          </span>
        </div>
        {blueprint.swatch.length > 0 && (
          <div className="flex items-center gap-0.5 shrink-0" title={blueprint.grade_summary}>
            {blueprint.swatch.map((hex, i) => (
              <span
                key={i}
                className="w-2.5 h-2.5 rounded-full border border-white/15"
                style={{ backgroundColor: hex }}
              />
            ))}
          </div>
        )}
      </div>

      <div className={`grid ${compact ? 'grid-cols-1 gap-1' : 'grid-cols-2 gap-1.5'} text-[10.5px]`}>
        <div className="flex items-start gap-1.5 text-[#b4b7bf]">
          <Film className="w-3 h-3 text-[#8d9099] shrink-0 mt-0.5" />
          <span className="leading-snug">{blueprint.framing_label}</span>
        </div>
        <div className="flex items-start gap-1.5 text-[#b4b7bf]">
          <Sliders className="w-3 h-3 text-[#8d9099] shrink-0 mt-0.5" />
          <span className="leading-snug">{blueprint.pace_summary}</span>
        </div>
        <div className="flex items-start gap-1.5 text-[#b4b7bf]">
          <Music2 className="w-3 h-3 text-[#8d9099] shrink-0 mt-0.5" />
          <span className="leading-snug">{blueprint.music_plan}</span>
        </div>
        <div className="flex items-start gap-1.5 text-[#b4b7bf]">
          <Type className="w-3 h-3 text-[#8d9099] shrink-0 mt-0.5" />
          <span className="leading-snug">
            {blueprint.captions_preview.length > 0
              ? `"${blueprint.captions_preview[0]}"`
              : blueprint.captions_style_label}
          </span>
        </div>
      </div>

      {!compact && blueprint.transitions.length > 0 && (
        <div className="flex flex-wrap gap-1 pt-0.5">
          {blueprint.transitions.map((t) => (
            <span
              key={t}
              className="px-1.5 py-0.5 rounded bg-black/35 border border-white/5 font-mono text-[9.5px] text-[#93979f]"
            >
              {t.replace('_', ' ')}
            </span>
          ))}
          {blueprint.bw_post_drop && (
            <span className="px-1.5 py-0.5 rounded bg-white/10 font-mono text-[9.5px] text-[#ecebe7]">
              B&W drop
            </span>
          )}
        </div>
      )}

      {!compact && blueprint.director_notes && (
        <p className="text-[10.5px] text-[#9ea2ab] leading-relaxed border-t border-white/5 pt-1.5">
          {blueprint.director_notes}
        </p>
      )}
    </div>
  );
}

/** Live draft preview shown when a user picks a style before sending. */
export function DraftStylePreview({
  style,
  musicUrl,
  durationSec,
  captionsText,
}: {
  style: EditStyle;
  musicUrl: string;
  durationSec: number | null;
  captionsText: string;
}) {
  const dur = durationSec ?? style.target_sec;
  return (
    <div className="rounded-xl border border-[#f0a81c]/35 bg-[#15171b] p-3 flex flex-col gap-2 cc-fade-in text-left">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <span className="text-[10px] uppercase tracking-[0.12em] font-semibold px-1.5 py-0.5 rounded bg-[#f0a81c]/15 text-[#ffd98a]">
            Edit preview
          </span>
          <span className="text-[12.5px] font-semibold text-[#ecebe7] truncate">{style.label}</span>
          <span className="text-[11px] font-mono text-[#8d9099]">{dur}s · 9:16 60fps</span>
        </div>
        <div className="flex items-center gap-1 shrink-0" title={style.grade_summary}>
          {style.swatch.map((hex, i) => (
            <span
              key={i}
              className="w-3 h-3 rounded-full border border-white/15"
              style={{ backgroundColor: hex }}
            />
          ))}
        </div>
      </div>

      <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[10.5px]">
        <div className="bg-black/25 rounded-lg px-2 py-1.5 border border-white/5">
          <span className="block text-[9.5px] text-[#6b6f78]">Framing</span>
          <span className="text-[#d6d4cf] font-medium">{style.framing_label}</span>
        </div>
        <div className="bg-black/25 rounded-lg px-2 py-1.5 border border-white/5">
          <span className="block text-[9.5px] text-[#6b6f78]">Cut Rhythm</span>
          <span className="text-[#d6d4cf] font-medium">{style.pace_summary}</span>
        </div>
        <div className="bg-black/25 rounded-lg px-2 py-1.5 border border-white/5">
          <span className="block text-[9.5px] text-[#6b6f78]">Color Grade</span>
          <span className="text-[#d6d4cf] font-medium">{style.grade_summary}</span>
        </div>
        <div className="bg-black/25 rounded-lg px-2 py-1.5 border border-white/5">
          <span className="block text-[9.5px] text-[#6b6f78]">Text & Audio</span>
          <span className="text-[#d6d4cf] font-medium">
            {captionsText.trim() ? `Custom: "${captionsText.split('|')[0].trim()}"` : style.caption_style_label}
            {musicUrl.trim() ? ' · Custom song' : ' · Auto beat/dialogue'}
          </span>
        </div>
      </div>
    </div>
  );
}

/** T3-Code-style interactive multi-choice question card rendered inside Director chat. */
export function QuestionCardGroup({
  questions,
  answered,
  selectedAnswers,
  disabled,
  onSubmitAnswers,
  onSkipAutoBuild,
}: {
  questions: DirectorQuestion[];
  answered: boolean;
  selectedAnswers?: Record<string, string[]> | null;
  disabled: boolean;
  onSubmitAnswers: (answers: Record<string, string[]>, customNote?: string) => void;
  onSkipAutoBuild: () => void;
}) {
  const [picks, setPicks] = useState<Record<string, string[]>>(() => {
    const init: Record<string, string[]> = {};
    for (const q of questions) {
      const rec = q.options.find((o) => o.recommended) ?? q.options[0];
      if (rec) init[q.id] = [rec.value];
    }
    return init;
  });
  const [customNote, setCustomNote] = useState('');

  if (answered) {
    const summary = questions
      .map((q) => {
        const vals = selectedAnswers?.[q.id] ?? [];
        const labels = vals.map((v) => q.options.find((o) => o.value === v)?.label ?? v);
        return `${q.header}: ${labels.join(', ') || 'Auto'}`;
      })
      .join(' · ');
    return (
      <div className="px-2.5 py-1.5 rounded-lg bg-[#181a1f] border border-[#2a2c31] text-[10.5px] text-[#9ea2ab] flex items-center gap-1.5">
        <Check className="w-3 h-3 text-[#5dd39e] shrink-0" />
        <span className="truncate">{summary}</span>
      </div>
    );
  }

  const toggle = (q: DirectorQuestion, val: string) => {
    setPicks((prev) => {
      const curr = prev[q.id] ?? [];
      if (q.multi_select) {
        const next = curr.includes(val) ? curr.filter((x) => x !== val) : [...curr, val];
        return { ...prev, [q.id]: next };
      }
      return { ...prev, [q.id]: [val] };
    });
  };

  return (
    <div className="rounded-xl border border-[#f0a81c]/40 bg-[#181a20] p-2.5 space-y-3 cc-fade-in">
      {questions.map((q) => {
        const cur = picks[q.id] ?? [];
        return (
          <div key={q.id} className="space-y-1.5">
            <div className="flex items-center gap-1.5">
              <span className="px-1.5 py-0.5 rounded bg-[#f0a81c]/15 text-[#ffd98a] font-mono text-[9.5px] uppercase tracking-wider">
                {q.header}
              </span>
              <p className="text-[11.5px] font-medium text-[#ecebe7] leading-snug">{q.question}</p>
            </div>
            <div className="space-y-1">
              {q.options.map((opt) => {
                const active = cur.includes(opt.value);
                return (
                  <button
                    key={opt.value}
                    type="button"
                    disabled={disabled}
                    onClick={() => toggle(q, opt.value)}
                    className={`w-full text-left px-2.5 py-1.5 rounded-lg border transition-all cursor-pointer flex items-start gap-2 ${
                      active
                        ? 'bg-[#f0a81c]/14 border-[#f0a81c]/70 text-[#ecebe7]'
                        : 'bg-[#121317] border-[#26282e] text-[#b4b7bf] hover:border-[#3c3f48] hover:text-[#ecebe7]'
                    }`}
                  >
                    <span
                      className={`mt-0.5 w-3.5 h-3.5 rounded-full border flex items-center justify-center shrink-0 ${
                        active ? 'border-[#f0a81c] bg-[#f0a81c] text-[#141517]' : 'border-[#4a4e57]'
                      }`}
                    >
                      {active && <Check className="w-2.5 h-2.5 stroke-[3]" />}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <span className="text-[11.5px] font-semibold">{opt.label}</span>
                        {opt.recommended && (
                          <span className="text-[9.5px] px-1 py-0.2 rounded bg-[#5dd39e]/15 text-[#8ae6ba] font-medium">
                            Recommended
                          </span>
                        )}
                      </div>
                      {opt.description && (
                        <p className="text-[10px] text-[#8d9099] leading-snug mt-0.5">
                          {opt.description}
                        </p>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
        );
      })}

      <input
        value={customNote}
        onChange={(e) => setCustomNote(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            onSubmitAnswers(picks, customNote);
          }
        }}
        placeholder="Optional note (e.g. 'focus on Walter White, hook: I AM THE DANGER')…"
        className="w-full h-7 px-2.5 rounded-lg bg-[#101114] border border-[#2a2c31] focus:border-[#f0a81c] text-[11px] text-[#ecebe7] placeholder-[#5b5f68] focus:outline-none"
      />

      <div className="flex items-center gap-1.5">
        <button
          type="button"
          disabled={disabled}
          onClick={() => onSubmitAnswers(picks, customNote)}
          className="flex-1 h-7 px-3 rounded-lg bg-[#f0a81c] hover:bg-[#ffc04d] disabled:opacity-45 text-[#141517] text-[11px] font-semibold flex items-center justify-center gap-1.5 cursor-pointer transition-colors"
        >
          <Send className="w-3 h-3" />
          <span>Confirm & build edit</span>
        </button>
        <button
          type="button"
          disabled={disabled}
          onClick={onSkipAutoBuild}
          className="h-7 px-2.5 rounded-lg bg-[#22252b] hover:bg-[#2c3038] border border-[#32363e] text-[10.5px] text-[#c8c7c2] flex items-center gap-1 cursor-pointer"
          title="Let AI choose everything and start immediately"
        >
          <Zap className="w-3 h-3 text-[#f0a81c]" />
          <span>Auto</span>
        </button>
      </div>
    </div>
  );
}
