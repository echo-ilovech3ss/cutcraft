import { useState } from 'react';
import { Check } from 'lucide-react';
import type { DirectorQuestion, EditBlueprint, EditStyle } from '../types';

function Swatch({ colors, title }: { colors: string[]; title?: string }) {
  if (colors.length === 0) return null;
  return (
    <div className="flex items-center gap-0.5 shrink-0" title={title}>
      {colors.map((hex, i) => (
        <span
          key={i}
          className="w-3 h-3 rounded-full border border-white/15"
          style={{ backgroundColor: hex }}
        />
      ))}
    </div>
  );
}

function Facts({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-[11px]">
      {rows
        .filter(([, v]) => v)
        .map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-[#6b6f78]">{k}</dt>
            <dd className="text-[#d6d4cf] leading-snug">{v}</dd>
          </div>
        ))}
    </dl>
  );
}

/** What the director decided for an edit: length, framing, rhythm, music and text. */
export function BlueprintCard({
  blueprint,
  compact = false,
}: {
  blueprint: EditBlueprint;
  compact?: boolean;
}) {
  const text =
    blueprint.captions_preview.length > 0
      ? `"${blueprint.captions_preview[0]}"`
      : blueprint.captions_style_label;
  return (
    <div className="border-t border-[#2a2c31] pt-2 space-y-2 text-[11px]">
      <div className="flex items-baseline justify-between gap-2">
        <p className="font-semibold text-[#ecebe7] truncate">
          {blueprint.style_label}
          <span className="ml-2 font-mono text-[10px] font-normal text-[#8d9099]">
            {Math.round(blueprint.duration_sec)} s at 60 fps
          </span>
        </p>
        <Swatch colors={blueprint.swatch} title={blueprint.grade_summary} />
      </div>
      <Facts
        rows={[
          ['Framing', blueprint.framing_label],
          ['Rhythm', blueprint.pace_summary],
          ['Music', blueprint.music_plan],
          ['Text', text],
        ]}
      />
      {!compact && blueprint.transitions.length > 0 && (
        <p className="text-[10.5px] text-[#93979f] font-mono">
          {blueprint.transitions.map((t) => t.replace('_', ' ')).join(', ')}
          {blueprint.bw_post_drop ? ', black and white after the drop' : ''}
        </p>
      )}
      {!compact && blueprint.director_notes && (
        <p className="text-[10.5px] text-[#9ea2ab] leading-relaxed">{blueprint.director_notes}</p>
      )}
    </div>
  );
}

/** Shown when a style is picked and nothing has been sent yet. */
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
  const text = captionsText.trim()
    ? `Your words: "${captionsText.split('|')[0].trim()}"`
    : style.caption_style_label;
  return (
    <div className="border-t border-[#2a2c31] pt-2 space-y-2 text-left">
      <div className="flex items-baseline justify-between gap-2">
        <p className="text-[12.5px] font-semibold text-[#ecebe7] truncate">
          {style.label}
          <span className="ml-2 font-mono text-[11px] font-normal text-[#8d9099]">{dur} s, 9:16</span>
        </p>
        <Swatch colors={style.swatch} title={style.grade_summary} />
      </div>
      <Facts
        rows={[
          ['Framing', style.framing_label],
          ['Rhythm', style.pace_summary],
          ['Grade', style.grade_summary],
          ['Text', text],
          ['Music', musicUrl.trim() ? 'The song you linked' : 'Chosen from the beat or the dialogue'],
        ]}
      />
    </div>
  );
}

/**
 * The questions the Director asks in chat. Every question has a recommended option that is already selected,
 * so confirming without touching anything takes the default. The note field carries what a menu cannot:
 * words for on-screen text in quotation marks, an @handle, or a music link.
 */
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
    const lines = questions.map((q) => {
      const vals = selectedAnswers?.[q.id] ?? [];
      const labels = vals.map((v) => q.options.find((o) => o.value === v)?.label ?? v);
      return `${q.header}: ${labels.join(', ') || 'default'}`;
    });
    return (
      <div className="text-[10.5px] text-[#9ea2ab] flex items-start gap-1.5">
        <Check className="w-3 h-3 text-[#5dd39e] shrink-0 mt-0.5" />
        <span>{lines.join('. ')}</span>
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
    <div className="space-y-4">
      {questions.map((q) => {
        const cur = picks[q.id] ?? [];
        return (
          <fieldset key={q.id} className="space-y-1.5">
            <legend className="text-[12px] font-medium text-[#ecebe7] leading-snug">{q.question}</legend>
            <div role={q.multi_select ? 'group' : 'radiogroup'} className="divide-y divide-[#24262b]">
              {q.options.map((opt) => {
                const active = cur.includes(opt.value);
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role={q.multi_select ? 'checkbox' : 'radio'}
                    aria-checked={active}
                    disabled={disabled}
                    onClick={() => toggle(q, opt.value)}
                    className={`w-full text-left py-1.5 flex items-start gap-2 cursor-pointer transition-colors ${
                      active ? 'text-[#ecebe7]' : 'text-[#9ea2ab] hover:text-[#ecebe7]'
                    }`}
                  >
                    <span
                      className={`mt-0.5 w-3.5 h-3.5 border flex items-center justify-center shrink-0 ${
                        q.multi_select ? 'rounded-[3px]' : 'rounded-full'
                      } ${active ? 'border-[#f0a81c] bg-[#f0a81c] text-[#141517]' : 'border-[#4a4e57]'}`}
                    >
                      {active && <Check className="w-2.5 h-2.5 stroke-[3]" />}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="text-[11.5px] font-medium">
                        {opt.label}
                        {opt.recommended && (
                          <span className="ml-2 text-[10px] font-normal text-[#8ae6ba]">recommended</span>
                        )}
                      </span>
                      {opt.description && (
                        <span className="block text-[10.5px] text-[#8d9099] leading-snug mt-0.5">
                          {opt.description}
                        </span>
                      )}
                    </span>
                  </button>
                );
              })}
            </div>
          </fieldset>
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
        aria-label="Extra detail for the edit"
        placeholder={'Words in "quotes" for on-screen text, your @handle, or a music link'}
        className="w-full h-8 px-2.5 rounded-md bg-[#101114] border border-[#2a2c31] focus:border-[#f0a81c] text-[11px] text-[#ecebe7] placeholder-[#5b5f68] focus:outline-none"
      />

      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={disabled}
          onClick={() => onSubmitAnswers(picks, customNote)}
          className="flex-1 h-8 px-3 rounded-md bg-[#f0a81c] hover:bg-[#ffc04d] disabled:opacity-45 text-[#141517] text-[11.5px] font-semibold cursor-pointer transition-colors"
        >
          Confirm and build
        </button>
        <button
          type="button"
          disabled={disabled}
          onClick={onSkipAutoBuild}
          className="h-8 px-3 rounded-md border border-[#32363e] hover:border-[#4a4e57] text-[11px] text-[#c8c7c2] cursor-pointer transition-colors"
          title="Take the recommended answer to every question and start"
        >
          Use the defaults
        </button>
      </div>
    </div>
  );
}
