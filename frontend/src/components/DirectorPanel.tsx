import { useEffect, useRef, useState } from 'react';
import {
  ArrowUp,
  Paperclip,
  X,
  Link2,
  Sliders,
  MessageSquare,
  Sparkles,
  Loader2,
} from 'lucide-react';
import { extractMediaUrls, formatTimecode } from '../api';
import type {
  JobState,
  SelectedTimelineItem,
  SkillManifest,
  VideoProbe,
} from '../types';

interface DirectorPanelProps {
  skills: SkillManifest[];
  activeJob: JobState | null;
  selectedItem: SelectedTimelineItem | null;
  selectedSkill: SkillManifest | null;
  message: string;
  attachedFiles: VideoProbe[];
  submitting: boolean;
  runError: string | null;
  onMessageChange: (v: string) => void;
  onSelectSkill: (s: SkillManifest | null) => void;
  onTriggerUpload: () => void;
  onRemoveFile: (path: string) => void;
  onSubmit: () => void;
}

export function DirectorPanel({
  skills,
  activeJob,
  selectedItem,
  selectedSkill,
  message,
  attachedFiles,
  submitting,
  runError,
  onMessageChange,
  onSelectSkill,
  onTriggerUpload,
  onRemoveFile,
  onSubmit,
}: DirectorPanelProps) {
  const [tab, setTab] = useState<'director' | 'inspector'>('director');
  const [slashIndex, setSlashIndex] = useState(0);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  // Switch automatically to Inspector when a clip/marker/caption is clicked
  useEffect(() => {
    if (selectedItem) {
      setTab('inspector');
    }
  }, [selectedItem]);

  // Slash-command autocomplete detection
  const slashMatch = message.match(/(?:^|\s)(\/[^\s]*)$/);
  const slashQuery = slashMatch ? slashMatch[1].toLowerCase() : null;
  const filteredSkills =
    slashQuery !== null
      ? skills.filter(
          (s) =>
            s.slash_command.toLowerCase().includes(slashQuery) ||
            s.name.toLowerCase().includes(slashQuery.slice(1))
        )
      : [];
  const showSlashMenu = slashQuery !== null && filteredSkills.length > 0;

  const detectedUrls = extractMediaUrls(message);

  const pickSlashSkill = (skill: SkillManifest) => {
    onSelectSkill(skill);
    if (slashMatch) {
      const idx = message.lastIndexOf(slashMatch[1]);
      const next = (message.slice(0, idx) + message.slice(idx + slashMatch[1].length)).trimStart();
      onMessageChange(next);
    }
    setSlashIndex(0);
    inputRef.current?.focus();
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (showSlashMenu) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSlashIndex((i) => (i + 1) % filteredSkills.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSlashIndex((i) => (i - 1 + filteredSkills.length) % filteredSkills.length);
        return;
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault();
        pickSlashSkill(filteredSkills[slashIndex] ?? filteredSkills[0]);
        return;
      }
      if (e.key === 'Escape') {
        onMessageChange(message.replace(/(?:^|\s)\/[^\s]*$/, ''));
        return;
      }
    }

    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      if (!submitting) onSubmit();
    }
  };

  const directorNotes =
    typeof activeJob?.analysis_summary?.director_notes === 'string'
      ? activeJob.analysis_summary.director_notes
      : null;

  return (
    <aside className="w-[348px] shrink-0 bg-[#181A1D] border-l border-[#2B2E33] flex flex-col min-h-0">
      {/* Right Panel Tabs */}
      <div className="h-9 shrink-0 border-b border-[#2B2E33] flex items-center px-2 gap-1 select-none">
        <button
          onClick={() => setTab('director')}
          className={`h-7 px-2.5 rounded-[2px] text-xs font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
            tab === 'director'
              ? 'bg-[#25282E] text-[#E8E6E1]'
              : 'text-[#93979F] hover:text-[#E8E6E1]'
          }`}
        >
          <MessageSquare className="w-3.5 h-3.5" />
          <span>Director</span>
        </button>
        <button
          onClick={() => setTab('inspector')}
          className={`h-7 px-2.5 rounded-[2px] text-xs font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
            tab === 'inspector'
              ? 'bg-[#25282E] text-[#E8E6E1]'
              : 'text-[#93979F] hover:text-[#E8E6E1]'
          }`}
        >
          <Sliders className="w-3.5 h-3.5" />
          <span>Effect controls</span>
        </button>
      </div>

      {tab === 'inspector' ? (
        /* Premiere-Style Effect Controls / Clip Inspector */
        <div className="flex-1 overflow-y-auto p-3 text-xs">
          {!selectedItem ? (
            <p className="text-[#666B73] leading-relaxed">
              Select any clip, caption, or marker on the timeline deck below to inspect source timing, motion transform, and keyframes.
            </p>
          ) : selectedItem.kind === 'clip' ? (
            <div className="space-y-4">
              <div className="pb-3 border-b border-[#2B2E33]">
                <p className="text-[11px] text-[#93979F] mb-0.5">{selectedItem.trackName}</p>
                <p className="text-sm font-medium text-[#E8E6E1] break-all">
                  {selectedItem.clip.name}
                </p>
                {selectedItem.clip.notes && (
                  <p className="text-[11px] text-[#93979F] mt-1 leading-snug">
                    {selectedItem.clip.notes}
                  </p>
                )}
              </div>

              <div className="space-y-1.5">
                <p className="text-[11px] font-medium text-[#93979F]">Timing</p>
                <div className="grid grid-cols-2 gap-2 font-mono text-[11px] tabular-nums">
                  <div className="bg-[#141517] border border-[#2B2E33] px-2 py-1.5 rounded-[2px]">
                    <span className="block text-[10px] text-[#666B73]">Timeline in</span>
                    <span className="text-[#E8E6E1]">
                      {formatTimecode(selectedItem.clip.start_sec)}
                    </span>
                  </div>
                  <div className="bg-[#141517] border border-[#2B2E33] px-2 py-1.5 rounded-[2px]">
                    <span className="block text-[10px] text-[#666B73]">Timeline out</span>
                    <span className="text-[#E8E6E1]">
                      {formatTimecode(selectedItem.clip.end_sec)}
                    </span>
                  </div>
                  <div className="bg-[#141517] border border-[#2B2E33] px-2 py-1.5 rounded-[2px]">
                    <span className="block text-[10px] text-[#666B73]">Source in</span>
                    <span className="text-[#E8E6E1]">
                      {selectedItem.clip.source_in_sec.toFixed(2)}s
                    </span>
                  </div>
                  <div className="bg-[#141517] border border-[#2B2E33] px-2 py-1.5 rounded-[2px]">
                    <span className="block text-[10px] text-[#666B73]">Speed</span>
                    <span className="text-[#E8E6E1]">
                      {(selectedItem.clip.speed * 100).toFixed(0)}%
                    </span>
                  </div>
                </div>
              </div>

              {selectedItem.clip.motion && (
                <div className="space-y-2 pt-2 border-t border-[#2B2E33]">
                  <p className="text-[11px] font-medium text-[#93979F]">Basic motion</p>
                  <div className="space-y-1.5 font-mono text-[11px] tabular-nums">
                    <div className="flex justify-between py-1 border-b border-[#22252A]">
                      <span className="text-[#93979F]">Scale</span>
                      <span className="text-[#E8E6E1]">
                        {selectedItem.clip.motion.scale.toFixed(1)}%
                      </span>
                    </div>
                    <div className="flex justify-between py-1 border-b border-[#22252A]">
                      <span className="text-[#93979F]">Center offset</span>
                      <span className="text-[#E8E6E1]">
                        {selectedItem.clip.motion.center_x.toFixed(3)},{' '}
                        {selectedItem.clip.motion.center_y.toFixed(3)}
                      </span>
                    </div>
                    <div className="flex justify-between py-1 border-b border-[#22252A]">
                      <span className="text-[#93979F]">Rotation</span>
                      <span className="text-[#E8E6E1]">
                        {selectedItem.clip.motion.rotation.toFixed(1)}°
                      </span>
                    </div>
                  </div>

                  {selectedItem.clip.motion.scale_keyframes.length > 0 && (
                    <div className="pt-1">
                      <p className="text-[11px] text-[#E5A00D] mb-1.5">
                        Scale keyframes ({selectedItem.clip.motion.scale_keyframes.length})
                      </p>
                      <div className="space-y-1 font-mono text-[11px] tabular-nums">
                        {selectedItem.clip.motion.scale_keyframes.map((kf, i) => (
                          <div
                            key={i}
                            className="flex justify-between bg-[#141517] border border-[#2B2E33] px-2 py-1 rounded-[2px]"
                          >
                            <span className="text-[#93979F]">+{kf.time_sec.toFixed(2)}s</span>
                            <span className="text-[#E8E6E1]">{kf.value.toFixed(1)}%</span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  {selectedItem.clip.motion.position_keyframes.length > 0 && (
                    <div className="pt-1">
                      <p className="text-[11px] text-[#E5A00D] mb-1.5">
                        Position keyframes ({selectedItem.clip.motion.position_keyframes.length})
                      </p>
                      <div className="space-y-1 font-mono text-[11px] tabular-nums">
                        {selectedItem.clip.motion.position_keyframes.map((kf, i) => (
                          <div
                            key={i}
                            className="flex justify-between bg-[#141517] border border-[#2B2E33] px-2 py-1 rounded-[2px]"
                          >
                            <span className="text-[#93979F]">+{kf.time_sec.toFixed(2)}s</span>
                            <span className="text-[#E8E6E1]">
                              {kf.x.toFixed(3)}, {kf.y.toFixed(3)}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          ) : selectedItem.kind === 'caption' ? (
            <div className="space-y-3">
              <p className="text-[11px] text-[#D2A354]">
                Caption #{selectedItem.caption.index}
              </p>
              <p className="text-sm text-[#E8E6E1] bg-[#141517] border border-[#2B2E33] p-2.5 rounded-[2px] leading-snug">
                {selectedItem.caption.text}
              </p>
              <div className="font-mono text-[11px] text-[#93979F] tabular-nums">
                {formatTimecode(selectedItem.caption.start_sec)} —{' '}
                {formatTimecode(selectedItem.caption.end_sec)}
              </div>
            </div>
          ) : (
            <div className="space-y-2">
              <p className="text-sm font-medium text-[#E8E6E1]">
                {selectedItem.marker.name}
              </p>
              <p className="text-xs text-[#93979F]">{selectedItem.marker.comment}</p>
              <p className="font-mono text-[11px] text-[#E5A00D] tabular-nums">
                {formatTimecode(selectedItem.marker.time_sec)}
              </p>
            </div>
          )}
        </div>
      ) : (
        /* Director Copilot Feed + Docked Composer */
        <div className="flex-1 min-h-0 flex flex-col">
          <div className="flex-1 overflow-y-auto p-3 space-y-3 text-xs">
            {runError && (
              <div className="p-2.5 rounded-[3px] bg-[#E06C75]/12 border border-[#E06C75]/40 text-[#F3B3B8]">
                {runError}
              </div>
            )}

            {activeJob ? (
              <>
                <div className="bg-[#141517] border border-[#2B2E33] rounded-[3px] p-2.5">
                  <div className="flex items-center justify-between text-[11px] text-[#93979F] mb-1">
                    <span className="font-mono text-[#E5A00D]">/{activeJob.skill_id}</span>
                    <span>{activeJob.model}</span>
                  </div>
                  <p className="text-[#E8E6E1] leading-relaxed break-words">
                    {activeJob.prompt}
                  </p>
                </div>

                <div className="bg-[#1C1E21] border border-[#2B2E33] rounded-[3px] p-2.5 space-y-2">
                  <div className="flex items-center gap-1.5 text-[11px] text-[#93979F]">
                    <Sparkles className="w-3 h-3 text-[#E5A00D]" />
                    <span>CutCraft status</span>
                  </div>
                  <p className="text-[#E8E6E1] leading-relaxed">
                    {activeJob.assistant_message.replace(/\*\*/g, '')}
                  </p>
                  {directorNotes && (
                    <div className="pt-2 border-t border-[#2B2E33]">
                      <span className="block text-[11px] text-[#E5A00D] mb-0.5">
                        AI Director notes
                      </span>
                      <p className="text-[#C8C7C2] leading-relaxed">{directorNotes}</p>
                    </div>
                  )}
                </div>
              </>
            ) : (
              <div className="space-y-3 text-[#93979F] leading-relaxed">
                <p className="text-[#E8E6E1] font-medium">Direct your edit</p>
                <p>
                  Type <span className="font-mono text-[#E5A00D]">/</span> to pick any built-in or linked laptop skill, paste a reel URL, or describe the pacing you want.
                </p>
                <p className="text-[11px] text-[#666B73]">
                  Frontier models in Director mode inspect extracted shot keyframes and beats to craft custom motion curves and transitions. Local models run in fast Router mode.
                </p>
              </div>
            )}
          </div>

          {/* Docked Prompt Composer */}
          <div className="p-2.5 border-t border-[#2B2E33] bg-[#141517] relative">
            {/* Slash-command autocomplete menu */}
            {showSlashMenu && (
              <div className="absolute bottom-full left-2.5 right-2.5 mb-1.5 bg-[#1C1E21] border border-[#3A3E45] rounded-[3px] shadow-xl overflow-hidden z-30">
                {filteredSkills.map((s, idx) => (
                  <button
                    key={s.id}
                    onClick={() => pickSlashSkill(s)}
                    className={`w-full text-left px-2.5 py-2 flex items-center justify-between gap-2 text-xs cursor-pointer ${
                      idx === slashIndex
                        ? 'bg-[#E5A00D]/15 text-[#E8E6E1]'
                        : 'text-[#C8C7C2] hover:bg-[#25282D]'
                    }`}
                  >
                    <div className="min-w-0">
                      <span className="font-medium block truncate">{s.name}</span>
                      <span className="text-[10.5px] text-[#93979F] block truncate">
                        {s.description}
                      </span>
                    </div>
                    <span className="font-mono text-[10.5px] text-[#E5A00D] shrink-0">
                      {s.slash_command}
                    </span>
                  </button>
                ))}
              </div>
            )}

            {/* Armed Skill / URL / Clip Chips */}
            {(selectedSkill || detectedUrls.length > 0 || attachedFiles.length > 0) && (
              <div className="flex flex-wrap gap-1 mb-2">
                {selectedSkill && (
                  <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[2px] bg-[#E5A00D]/15 border border-[#E5A00D]/40 text-[11px] text-[#F3D082] font-mono">
                    {selectedSkill.slash_command}
                    <button
                      onClick={() => onSelectSkill(null)}
                      className="hover:text-white cursor-pointer"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </span>
                )}
                {detectedUrls.map((u) => (
                  <span
                    key={u}
                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[2px] bg-[#22252A] border border-[#32363D] text-[10.5px] text-[#93979F] max-w-[200px] truncate"
                  >
                    <Link2 className="w-2.5 h-2.5 shrink-0 text-[#5DC284]" />
                    <span className="truncate">{u.replace(/^https?:\/\//, '')}</span>
                  </span>
                ))}
                {attachedFiles.map((f) => (
                  <span
                    key={f.path}
                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[2px] bg-[#22252A] border border-[#32363D] text-[10.5px] text-[#C8C7C2]"
                  >
                    <span className="truncate max-w-[120px]">{f.filename}</span>
                    <button
                      onClick={() => onRemoveFile(f.path)}
                      className="hover:text-white cursor-pointer"
                    >
                      <X className="w-2.5 h-2.5" />
                    </button>
                  </span>
                ))}
              </div>
            )}

            <textarea
              ref={inputRef}
              rows={3}
              value={message}
              onChange={(e) => {
                onMessageChange(e.target.value);
                setSlashIndex(0);
              }}
              onKeyDown={handleKeyDown}
              placeholder="Paste reel URL, type / for skills, or give editing notes..."
              className="w-full bg-[#1C1E21] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] px-2.5 py-2 text-xs text-[#E8E6E1] placeholder-[#666B73] focus:outline-none resize-none leading-relaxed"
            />

            <div className="flex items-center justify-between mt-2">
              <button
                onClick={onTriggerUpload}
                className="h-7 px-2 rounded-[2px] hover:bg-[#22252A] text-[11px] text-[#93979F] hover:text-[#E8E6E1] flex items-center gap-1 cursor-pointer"
              >
                <Paperclip className="w-3.5 h-3.5" />
                <span>Attach media</span>
              </button>

              <button
                onClick={onSubmit}
                disabled={
                  submitting ||
                  (!message.trim() && !selectedSkill && attachedFiles.length === 0)
                }
                className="h-7 px-3 rounded-[2px] bg-[#E5A00D] hover:bg-[#F0AE24] disabled:opacity-35 text-[#141517] font-medium text-xs flex items-center gap-1 cursor-pointer transition-colors"
              >
                {submitting ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <ArrowUp className="w-3.5 h-3.5" />
                )}
                <span>Build timeline</span>
              </button>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
