import { useEffect, useRef, useState } from 'react';
import {
  Paperclip,
  X,
  Link2,
  Sliders,
  MessageSquare,
  Loader2,
  Music2,
  Timer,
  Type,
  ChevronDown,
  Download,
  Film,
  CheckCircle2,
  Zap,
  Plus,
} from 'lucide-react';
import { api, extractMediaUrls, formatTimecode } from '../api';
import { FALLBACK_STYLES, StyleGallery } from './StyleGallery';
import { BlueprintCard, DraftStylePreview, QuestionCardGroup } from './BlueprintCard';
import { ReferenceSlot } from './ReferenceSlot';
import type {
  DirectorThread,
  EditStyle,
  JobState,
  ReferenceRecord,
  SelectedTimelineItem,
  SkillManifest,
  VideoProbe,
} from '../types';

interface DirectorPanelProps {
  skills: SkillManifest[];
  activeJob: JobState | null;
  activeThread: DirectorThread | null;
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
  onSubmit: (opts?: { autoBuild?: boolean; overrideText?: string; answers?: Record<string, string[]> }) => void;
  onNewThread: () => void;
  styles: EditStyle[];
  selectedStyle: string | null;
  onSelectStyle: (id: string | null) => void;
  musicUrl: string;
  onMusicUrlChange: (v: string) => void;
  durationSec: number | null;
  onDurationChange: (v: number | null) => void;
  captionsText: string;
  onCaptionsChange: (v: string) => void;
  renderingFinal: boolean;
  onRenderFinal: (jobId: string) => void;
  reference: ReferenceRecord | null;
  referenceRegistering: boolean;
  referenceError: string | null;
  onAttachReferenceUrl: (url: string) => void;
  onAttachReferenceFile: (file: File) => void;
  onRemoveReference: () => void;
}

function RichText({ text }: { text: string }) {
  const parts = text.split(/(\*\*[^*]+\*\*|\*[^*]+\*)/g);
  return (
    <>
      {parts.map((p, i) => {
        if (p.startsWith('**') && p.endsWith('**')) {
          return (
            <strong key={i} className="font-semibold text-[#ffffff]">
              {p.slice(2, -2)}
            </strong>
          );
        }
        if (p.startsWith('*') && p.endsWith('*')) {
          return (
            <em key={i} className="italic text-[#ffd98a]">
              {p.slice(1, -1)}
            </em>
          );
        }
        return <span key={i}>{p}</span>;
      })}
    </>
  );
}

export function DirectorPanel({
  skills,
  activeJob,
  activeThread,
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
  onNewThread,
  styles,
  selectedStyle,
  onSelectStyle,
  musicUrl,
  onMusicUrlChange,
  durationSec,
  onDurationChange,
  captionsText,
  onCaptionsChange,
  renderingFinal,
  onRenderFinal,
  reference,
  referenceRegistering,
  referenceError,
  onAttachReferenceUrl,
  onAttachReferenceFile,
  onRemoveReference,
}: DirectorPanelProps) {
  const [tab, setTab] = useState<'director' | 'inspector'>('director');
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const styleList = styles.length ? styles : FALLBACK_STYLES;
  const styleObj = styleList.find((s) => s.id === selectedStyle) ?? null;
  const [slashIndex, setSlashIndex] = useState(0);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const feedEndRef = useRef<HTMLDivElement>(null);

  // Switch automatically to Inspector when a clip/marker/caption is clicked
  useEffect(() => {
    if (selectedItem) {
      setTab('inspector');
    }
  }, [selectedItem]);

  useEffect(() => {
    feedEndRef.current?.scrollIntoView({ behavior: 'auto', block: 'end' });
  }, [activeThread?.id, activeThread?.messages.length, activeJob?.status, submitting]);

  // Slash-command autocomplete detection
  const slashMatch = message.match(/(?:^|\s)(\/[^\s]*)$/);
  const slashQuery = slashMatch ? slashMatch[1].toLowerCase() : null;
  const filteredSkills =
    slashQuery !== null
      ? skills.filter(
          (s) =>
            s.role !== 'specialist' &&
            s.role !== 'bible' &&
            (s.slash_command.toLowerCase().includes(slashQuery) ||
              s.name.toLowerCase().includes(slashQuery.slice(1)))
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

  const summary = activeJob?.analysis_summary ?? null;
  const directorNotes = typeof summary?.director_notes === 'string' ? summary.director_notes : null;
  // A reference edit reports how closely the render matches the reference, and what was decided on the way.
  const isDnaEdit = summary?.pipeline === 'edit_dna';
  const fidelitySummary = typeof summary?.fidelity_summary === 'string' ? summary.fidelity_summary : null;
  const matchedReference = summary?.matched_reference === true;
  const editNotes = Array.isArray(summary?.notes)
    ? (summary.notes as unknown[]).filter((n): n is string => typeof n === 'string' && n.trim() !== '')
    : [];

  const threadMessages = activeThread?.messages ?? [];
  const canSend =
    !submitting &&
    (Boolean(message.trim()) ||
      Boolean(selectedSkill) ||
      Boolean(selectedStyle) ||
      attachedFiles.length > 0);

  return (
    <aside className="w-[380px] shrink-0 bg-[#141518] border-l border-[#2a2c31] flex flex-col min-h-0">
      {/* Right Panel Tabs */}
      <div className="h-9 shrink-0 border-b border-[#2B2E33] flex items-center justify-between px-2 gap-1 select-none">
        <div className="flex items-center gap-1">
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

        {tab === 'director' && (
          <button
            onClick={onNewThread}
            title="Start a fresh Director thread"
            className="h-6 px-2 rounded bg-[#1d1f24] hover:bg-[#262930] border border-[#2c2f36] text-[10.5px] text-[#c8c7c2] flex items-center gap-1 cursor-pointer"
          >
            <Plus className="w-3 h-3" />
            <span>New chat</span>
          </button>
        )}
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
                {formatTimecode(selectedItem.caption.start_sec)} to{' '}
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
        /* Interactive T3-Code-Style Director Thread + Composer */
        <div className="flex-1 min-h-0 flex flex-col">
          <div className="flex-1 overflow-y-auto p-3 space-y-3 text-xs">
            {runError && (
              <div className="p-2.5 rounded-[3px] bg-[#E06C75]/12 border border-[#E06C75]/40 text-[#F3B3B8]">
                {runError}
              </div>
            )}

            {threadMessages.length > 0 ? (
              <>
                {threadMessages.map((m) => (
                  <div key={m.id} className="space-y-2">
                    {m.role === 'user' ? (
                      <div className="ml-6 rounded-xl bg-[#1f2229] border border-[#2f333d] px-3 py-2 text-[#ecebe7]">
                        <p className="leading-relaxed break-words">{m.text}</p>
                        {m.attachments.length > 0 && (
                          <div className="flex flex-wrap gap-1 mt-1.5">
                            {m.attachments.map((att) => (
                              <span
                                key={att}
                                className="px-1.5 py-0.5 rounded bg-black/35 text-[10px] font-mono text-[#a2a5ad]"
                              >
                                {att}
                              </span>
                            ))}
                          </div>
                        )}
                      </div>
                    ) : (
                      <div className="space-y-2">
                        <p className="text-[10.5px] font-medium text-[#ffd98a]">Director</p>
                        <div className="text-[#E8E6E1] leading-relaxed pl-0.5">
                          <RichText text={m.text} />
                        </div>

                        {m.questions.length > 0 && (
                          <QuestionCardGroup
                            questions={m.questions}
                            answered={m.answered}
                            selectedAnswers={m.selected_answers}
                            disabled={submitting}
                            onSubmitAnswers={(answers, customNote) =>
                              onSubmit({
                                answers,
                                overrideText: customNote?.trim() || undefined,
                              })
                            }
                            onSkipAutoBuild={() => onSubmit({ autoBuild: true })}
                          />
                        )}

                        {m.blueprint && <BlueprintCard blueprint={m.blueprint} />}
                      </div>
                    )}
                  </div>
                ))}

                {submitting && (
                  <div className="flex items-center gap-2 text-[11px] text-[#b4b7bf]">
                    <Loader2 className="w-3.5 h-3.5 text-[#f0a81c] animate-spin shrink-0" />
                    <span>Reading the reference and your clips.</span>
                  </div>
                )}

                {activeJob && (
                  <div className="space-y-2 pt-1">
                    {activeJob.status === 'running' && (
                      <div className="text-[11px] text-[#d6d4cf] flex items-center gap-2">
                        <Loader2 className="w-3.5 h-3.5 text-[#f0a81c] animate-spin shrink-0" />
                        <span className="truncate">
                          {activeJob.steps.find((s) => s.status === 'working')?.label ?? 'Rendering…'}
                        </span>
                      </div>
                    )}

                    {activeJob.status === 'completed' && activeJob.exports?.preview_video && (
                      <div className="border-t border-[#2a2c31] pt-3 space-y-2.5">
                        <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[#bdf0d6]">
                          <CheckCircle2 className="w-3.5 h-3.5" />
                          <span>Your edit is ready</span>
                        </div>
                        {directorNotes && (
                          <p className="text-[11px] text-[#c8c7c2] leading-relaxed">{directorNotes}</p>
                        )}
                        {isDnaEdit && fidelitySummary && (
                          <p className="text-[11px] text-[#c8c7c2] leading-relaxed">
                            <span className={matchedReference ? 'text-[#8ae6ba]' : 'text-[#f0a81c]'}>
                              {matchedReference ? 'Matches the reference. ' : 'Close to the reference, not exact. '}
                            </span>
                            {fidelitySummary}
                          </p>
                        )}
                        {isDnaEdit && editNotes.length > 0 && (
                          <ul className="text-[10.5px] text-[#9ea2ab] leading-snug space-y-0.5 list-disc pl-4">
                            {editNotes.map((n, i) => (
                              <li key={i}>{n}</li>
                            ))}
                          </ul>
                        )}
                        <div className="flex flex-wrap gap-1.5">
                          <a
                            href={api.downloadUrl(activeJob.id, activeJob.exports.final_video ? 'final_video' : 'preview_video')}
                            download
                            className="h-7 px-2.5 rounded-md bg-[#f0a81c] hover:bg-[#ffc04d] text-[#141517] text-[11px] font-semibold flex items-center gap-1"
                          >
                            <Download className="w-3 h-3" />
                            {activeJob.exports.final_video ? 'Download 1080p' : 'Download video'}
                          </a>
                          {!activeJob.exports.final_video && activeJob.analysis_summary?.quality === 'preview' && (
                            <button
                              onClick={() => onRenderFinal(activeJob.id)}
                              disabled={renderingFinal}
                              className="h-7 px-2.5 rounded-md bg-[#22252a] hover:bg-[#2c3037] border border-[#33363c] text-[11px] text-[#ecebe7] flex items-center gap-1 cursor-pointer disabled:opacity-60"
                            >
                              {renderingFinal ? <Loader2 className="w-3 h-3 animate-spin" /> : <Film className="w-3 h-3" />}
                              {renderingFinal ? 'Rendering 1080p…' : 'Render 1080p'}
                            </button>
                          )}
                        </div>
                        <div className={`flex flex-wrap gap-1 ${isDnaEdit ? 'hidden' : ''}`}>
                          {[
                            { label: 'Faster cuts', text: 'Make the post-drop cuts twice as fast' },
                            { label: 'Dark Psych look', text: 'Switch to Dark Psych / Sigma style' },
                            { label: 'Cinema Hook', text: 'Switch to Cinema Hook with 21:9 bars' },
                          ].map((q) => (
                            <button
                              key={q.label}
                              onClick={() => onSubmit({ overrideText: q.text, autoBuild: true })}
                              disabled={submitting}
                              className="px-2 py-0.5 rounded-md border border-[#2f333a] hover:border-[#4a4e57] text-[10px] text-[#b4b7bf] hover:text-[#ecebe7] cursor-pointer"
                            >
                              {q.label}
                            </button>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </>
            ) : activeJob ? (
              /* Fallback display when viewing an older standalone job */
              <div className="space-y-2.5">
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
                  <p className="text-[#E8E6E1] leading-relaxed">
                    {activeJob.assistant_message.replace(/\*\*/g, '')}
                  </p>
                </div>
              </div>
            ) : (
              <div className="space-y-3 text-[#93979F] leading-relaxed">
                <p className="text-[#E8E6E1] font-medium text-[13px]">Director</p>
                <p>
                  Attach your clips or grab a scene from <span className="text-[#E5A00D]">MovieBox</span>, then say what you are going for, or send <span className="text-[#ecebe7]">"edit this"</span>. With a reference reel in the slot above, I ask at most three questions about what the reel cannot tell me, then build the edit from it.
                </p>
                {styleObj && (
                  <DraftStylePreview
                    style={styleObj}
                    musicUrl={musicUrl}
                    durationSec={durationSec}
                    captionsText={captionsText}
                  />
                )}
                {attachedFiles.length > 0 && (
                  <div className="flex flex-wrap gap-1.5 pt-1">
                    <button
                      onClick={() => onSubmit({ overrideText: 'Ask me how I want this edited' })}
                      disabled={submitting}
                      className="px-2.5 py-1 rounded-lg bg-[#f0a81c]/15 hover:bg-[#f0a81c]/25 border border-[#f0a81c]/45 text-[11px] text-[#ffd98a] font-medium cursor-pointer"
                    >
                      Ask me questions first
                    </button>
                    <button
                      onClick={() => onSubmit({ autoBuild: true })}
                      disabled={submitting}
                      className="px-2.5 py-1 rounded-lg bg-[#22252a] hover:bg-[#2c3037] border border-[#32363d] text-[11px] text-[#d6d4cf] cursor-pointer"
                    >
                      Auto-build now
                    </button>
                  </div>
                )}
              </div>
            )}
            <div ref={feedEndRef} />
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

            {/* Reference video slot */}
            <div className="mb-2">
              <ReferenceSlot
                reference={reference}
                registering={referenceRegistering}
                error={referenceError}
                onAttachUrl={onAttachReferenceUrl}
                onAttachFile={onAttachReferenceFile}
                onRemove={onRemoveReference}
              />
            </div>

            {/* Edit style chips */}
            <div className="mb-2">
              <StyleGallery styles={styles} selected={selectedStyle} onSelect={onSelectStyle} compact />
            </div>

            {/* Advanced: music, length, captions */}
            <button
              onClick={() => setAdvancedOpen((v) => !v)}
              className="mb-1.5 flex items-center gap-1 text-[10.5px] text-[#8d9099] hover:text-[#ecebe7] cursor-pointer"
            >
              <ChevronDown className={`w-3 h-3 transition-transform ${advancedOpen ? '' : '-rotate-90'}`} />
              <span>Music, length and captions</span>
              {(musicUrl || durationSec || captionsText) && <span className="w-1.5 h-1.5 rounded-full bg-[#f0a81c]" />}
            </button>
            {advancedOpen && (
              <div className="mb-2 space-y-1.5">
                <label className="flex items-center gap-1.5 h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33] focus-within:border-[#E5A00D]">
                  <Music2 className="w-3 h-3 text-[#8d9099] shrink-0" />
                  <input
                    value={musicUrl}
                    onChange={(e) => onMusicUrlChange(e.target.value)}
                    placeholder="Song link (YouTube or SoundCloud), optional"
                    className="flex-1 min-w-0 bg-transparent text-[11px] text-[#E8E6E1] placeholder-[#5b5f68] focus:outline-none"
                  />
                </label>
                <div className="flex items-center gap-2 h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33]">
                  <Timer className="w-3 h-3 text-[#8d9099] shrink-0" />
                  <input
                    type="range"
                    min={6}
                    max={45}
                    step={1}
                    value={durationSec ?? styleObj?.target_sec ?? 18}
                    onChange={(e) => onDurationChange(Number(e.target.value))}
                    className="flex-1 accent-[#f0a81c]"
                  />
                  <span className="font-mono text-[10.5px] text-[#E8E6E1] w-9 text-right tabular-nums">
                    {durationSec ?? styleObj?.target_sec ?? 18}s
                  </span>
                  {durationSec && (
                    <button onClick={() => onDurationChange(null)} className="text-[#6b6f78] hover:text-white cursor-pointer" title="Use style default">
                      <X className="w-3 h-3" />
                    </button>
                  )}
                </div>
                <label className="flex items-center gap-1.5 h-7 px-2 rounded-md bg-[#1C1E21] border border-[#2B2E33] focus-within:border-[#E5A00D]">
                  <Type className="w-3 h-3 text-[#8d9099] shrink-0" />
                  <input
                    value={captionsText}
                    onChange={(e) => onCaptionsChange(e.target.value)}
                    placeholder="Captions: hook line | second line"
                    className="flex-1 min-w-0 bg-transparent text-[11px] text-[#E8E6E1] placeholder-[#5b5f68] focus:outline-none"
                  />
                </label>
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
              rows={2}
              value={message}
              onChange={(e) => {
                onMessageChange(e.target.value);
                setSlashIndex(0);
              }}
              onKeyDown={handleKeyDown}
              placeholder={
                threadMessages.length > 0
                  ? 'Ask to tweak pacing, style, hook text, or 1080p…'
                  : styleObj
                    ? `Describe your ${styleObj.label} edit (or hit Send)…`
                    : 'Describe your edit, or just say "edit this"…'
              }
              className="w-full bg-[#1C1E21] border border-[#2B2E33] focus:border-[#E5A00D] rounded-lg px-2.5 py-2 text-xs text-[#E8E6E1] placeholder-[#666B73] focus:outline-none resize-none leading-relaxed"
            />

            <div className="flex items-center justify-between mt-2 gap-1.5">
              <button
                onClick={onTriggerUpload}
                className="h-7 px-2 rounded-[2px] hover:bg-[#22252A] text-[11px] text-[#93979F] hover:text-[#E8E6E1] flex items-center gap-1 cursor-pointer"
              >
                <Paperclip className="w-3.5 h-3.5" />
                <span>Attach</span>
              </button>

              <div className="flex items-center gap-1.5">
                {attachedFiles.length > 0 && (
                  <button
                    onClick={() => onSubmit({ autoBuild: true })}
                    disabled={!canSend}
                    title="Skip questions and auto-build immediately"
                    className="h-8 px-2.5 rounded-lg bg-[#22252A] hover:bg-[#2d3138] disabled:opacity-35 border border-[#32363D] text-[#ecebe7] text-[11px] flex items-center gap-1 cursor-pointer transition-colors"
                  >
                    <Zap className="w-3 h-3 text-[#E5A00D]" />
                    <span>Auto</span>
                  </button>
                )}
                <button
                  onClick={() => onSubmit()}
                  disabled={!canSend}
                  className="h-8 px-3.5 rounded-lg bg-[#E5A00D] hover:bg-[#F0AE24] disabled:opacity-35 text-[#141517] font-semibold text-xs flex items-center gap-1 cursor-pointer transition-colors"
                >
                  {submitting ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : null}
                  <span>
                    {threadMessages.length > 0
                      ? 'Send'
                      : selectedStyle
                        ? `Edit with ${styleObj?.label ?? selectedStyle}`
                        : 'Send'}
                  </span>
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
