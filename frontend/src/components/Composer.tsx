import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowUp,
  Film,
  Link2,
  Loader2,
  Paperclip,
  Sparkles,
  X,
} from 'lucide-react';
import type { SkillManifest, VideoProbe } from '../types';
import { api, extractMediaUrls } from '../api';

interface ComposerProps {
  skills: SkillManifest[];
  selectedSkill: SkillManifest | null;
  message: string;
  attachedFiles: VideoProbe[];
  submitting: boolean;
  onMessageChange: (val: string) => void;
  onSelectSkill: (skill: SkillManifest | null) => void;
  onAttachFiles: (files: VideoProbe[]) => void;
  onRemoveFile: (path: string) => void;
  onSubmit: () => void;
}

export function Composer({
  skills,
  selectedSkill,
  message,
  attachedFiles,
  submitting,
  onMessageChange,
  onSelectSkill,
  onAttachFiles,
  onRemoveFile,
  onSubmit,
}: ComposerProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [uploading, setUploading] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [activeSuggestionIdx, setActiveSuggestionIdx] = useState(0);
  const [dismissedSlash, setDismissedSlash] = useState(false);

  // Detect active slash command query (at start of input or after whitespace)
  const slashMatch = useMemo(() => {
    const match = message.match(/(?:^|\s)(\/[^\s]*)$/);
    return match ? match[1] : null;
  }, [message]);

  const filteredSkills = useMemo(() => {
    if (!slashMatch) return [];
    const query = slashMatch.slice(1).toLowerCase();
    return skills.filter((s) => {
      const cmd = s.slash_command.replace(/^\//, '').toLowerCase();
      return (
        cmd.includes(query) ||
        s.name.toLowerCase().includes(query) ||
        s.id.toLowerCase().includes(query) ||
        s.tags.some((t) => t.toLowerCase().includes(query))
      );
    });
  }, [slashMatch, skills]);

  const showSlashMenu = Boolean(slashMatch && !dismissedSlash && filteredSkills.length > 0);

  useEffect(() => {
    setActiveSuggestionIdx(0);
    setDismissedSlash(false);
  }, [slashMatch]);

  const detectedUrls = useMemo(() => extractMediaUrls(message), [message]);

  const pickSkill = (skill: SkillManifest) => {
    onSelectSkill(skill);
    // Strip the trailing slash trigger from the message
    const cleaned = message.replace(/(?:^|\s)(\/[^\s]*)$/, '').trimStart();
    onMessageChange(cleaned ? `${cleaned} ` : '');
    setDismissedSlash(true);
    textareaRef.current?.focus();
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (showSlashMenu) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setActiveSuggestionIdx((i) => (i + 1) % filteredSkills.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setActiveSuggestionIdx(
          (i) => (i - 1 + filteredSkills.length) % filteredSkills.length
        );
        return;
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault();
        const chosen = filteredSkills[activeSuggestionIdx];
        if (chosen) pickSkill(chosen);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        setDismissedSlash(true);
        return;
      }
    }

    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      if (!submitting && !uploading && (message.trim() || selectedSkill || attachedFiles.length > 0)) {
        onSubmit();
      }
    }
  };

  const handleFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = e.target.files;
    if (!files || files.length === 0) return;
    setUploading(true);
    setUploadError(null);
    try {
      const res = await api.uploadMedia(files);
      if (res.files && res.files.length > 0) {
        onAttachFiles(res.files);
      } else {
        setUploadError('Uploaded file could not be probed as media.');
      }
    } catch (err) {
      setUploadError(err instanceof Error ? err.message : 'Upload failed');
    } finally {
      setUploading(false);
      e.target.value = '';
    }
  };

  const canSubmit =
    !submitting &&
    !uploading &&
    (message.trim().length > 0 || selectedSkill !== null || attachedFiles.length > 0);

  return (
    <div className="shrink-0 px-4 sm:px-6 pb-4 pt-2 bg-gradient-to-t from-[#0b0c10] via-[#0b0c10] to-transparent">
      <div className="max-w-4xl mx-auto relative">
        {/* Slash Command Autocomplete Popover */}
        {showSlashMenu && (
          <div className="absolute bottom-full left-0 right-0 mb-2 rounded-xl bg-[#141824] border border-[#2b3248] shadow-2xl shadow-black/70 overflow-hidden z-40">
            <div className="px-3 py-1.5 border-b border-[#202638] flex items-center justify-between text-[10.5px] text-zinc-400">
              <span className="font-semibold uppercase tracking-wider text-indigo-300">
                Skills
              </span>
              <span className="font-mono text-[10px] text-zinc-500">
                ↑↓ navigate · Enter select · Esc close
              </span>
            </div>
            <div className="max-h-56 overflow-y-auto p-1">
              {filteredSkills.map((skill, idx) => {
                const active = idx === activeSuggestionIdx;
                return (
                  <button
                    key={skill.id}
                    type="button"
                    onMouseDown={(e) => {
                      e.preventDefault();
                      pickSkill(skill);
                    }}
                    onMouseEnter={() => setActiveSuggestionIdx(idx)}
                    className={`w-full text-left px-3 py-2 rounded-lg flex items-center justify-between gap-3 transition-colors cursor-pointer ${
                      active ? 'bg-indigo-500/20 text-white' : 'hover:bg-[#1b2030] text-zinc-200'
                    }`}
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="font-mono text-xs text-indigo-300 font-semibold">
                          {skill.slash_command}
                        </span>
                        <span className="text-xs font-medium text-zinc-100">
                          {skill.name}
                        </span>
                      </div>
                      <p className="text-[11px] text-zinc-400 truncate mt-0.5">
                        {skill.description}
                      </p>
                    </div>
                    {skill.category && (
                      <span className="text-[10px] px-1.5 py-0.5 rounded bg-[#0d1018] border border-[#252b3d] text-zinc-400 shrink-0">
                        {skill.category}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
          </div>
        )}

        {/* Composer Container */}
        <div className="rounded-2xl bg-[#131620] border border-[#262c3f] focus-within:border-indigo-500/60 shadow-xl shadow-black/40 transition-colors">
          {/* Active Chips Row: Skill + Attached Media + Detected URLs */}
          {(selectedSkill || attachedFiles.length > 0 || detectedUrls.length > 0) && (
            <div className="px-3.5 pt-3 flex flex-wrap items-center gap-1.5">
              {selectedSkill && (
                <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-indigo-500/18 border border-indigo-400/40 text-xs font-medium text-indigo-200">
                  <Sparkles className="w-3 h-3 text-indigo-300" />
                  <span>+ {selectedSkill.name}</span>
                  <button
                    type="button"
                    onClick={() => onSelectSkill(null)}
                    className="ml-0.5 hover:text-white cursor-pointer"
                    title="Clear selected skill"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              )}

              {attachedFiles.map((file) => (
                <span
                  key={file.path}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-cyan-500/12 border border-cyan-500/35 text-xs text-cyan-200"
                >
                  <Film className="w-3 h-3 text-cyan-300" />
                  <span className="max-w-[160px] truncate">{file.filename}</span>
                  <span className="text-[10px] font-mono text-cyan-300/75 tabular-nums">
                    {file.duration_sec.toFixed(1)}s
                  </span>
                  <button
                    type="button"
                    onClick={() => onRemoveFile(file.path)}
                    className="ml-0.5 hover:text-white cursor-pointer"
                    title="Remove attached clip"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}

              {detectedUrls.map((url) => (
                <span
                  key={url}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-fuchsia-500/12 border border-fuchsia-500/35 text-[11px] text-fuchsia-200 max-w-[240px]"
                >
                  <Link2 className="w-3 h-3 text-fuchsia-300 shrink-0" />
                  <span className="truncate font-mono">{url}</span>
                </span>
              ))}
            </div>
          )}

          {/* Textarea */}
          <textarea
            ref={textareaRef}
            rows={2}
            value={message}
            onChange={(e) => onMessageChange(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Type / for skills, paste an Instagram / YouTube / TikTok URL, or describe your edit..."
            className="w-full resize-none bg-transparent px-4 py-3 text-sm text-zinc-100 placeholder:text-zinc-500 focus:outline-none leading-relaxed"
          />

          {/* Upload Error */}
          {uploadError && (
            <div className="px-4 pb-2 text-xs text-rose-400">{uploadError}</div>
          )}

          {/* Bottom Controls Row */}
          <div className="px-3 pb-2.5 pt-1 flex items-center justify-between gap-2 border-t border-[#1c202e]">
            <div className="flex items-center gap-2">
              <input
                ref={fileInputRef}
                type="file"
                multiple
                accept="video/*,audio/*,image/*"
                onChange={handleFileChange}
                className="hidden"
              />
              <button
                type="button"
                onClick={() => fileInputRef.current?.click()}
                disabled={uploading}
                className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-[#1a1e2c] hover:bg-[#22283a] border border-[#2a3147] text-xs font-medium text-zinc-300 hover:text-white transition-colors cursor-pointer disabled:opacity-60"
              >
                {uploading ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin text-indigo-400" />
                ) : (
                  <Paperclip className="w-3.5 h-3.5 text-zinc-400" />
                )}
                <span>{uploading ? 'Uploading...' : 'Attach Clips'}</span>
              </button>

              <span className="hidden sm:inline text-[11px] text-zinc-500">
                Type <kbd className="px-1 py-0.5 rounded bg-[#1a1e2c] border border-[#2a3147] font-mono text-[10px] text-zinc-300">/</kbd> for skills
              </span>
            </div>

            <button
              type="button"
              onClick={onSubmit}
              disabled={!canSubmit}
              className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-500 text-xs font-semibold text-white transition-all cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed shadow-sm shadow-indigo-600/30"
            >
              {submitting ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <ArrowUp className="w-3.5 h-3.5" />
              )}
              <span>{submitting ? 'Starting...' : 'Run Edit'}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
