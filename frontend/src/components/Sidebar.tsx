import {
  FolderPlus,
  RefreshCw,
  Plus,
  Film,
  Scissors,
  Captions,
  Shuffle,
  Layers,
  Clock,
  CheckCircle2,
  AlertCircle,
  Loader2,
  Upload,
  MessageSquare,
} from 'lucide-react';
import type { DirectorThread, JobState, LibraryItem, SkillManifest, VideoProbe } from '../types';
import { InboxSection } from './InboxSection';
import { StylePreview } from './StyleGallery';

interface SidebarProps {
  onOpenMovieBox: () => void;
  skills: SkillManifest[];
  jobs: JobState[];
  threads: DirectorThread[];
  activeThreadId: string | null;
  attachedFiles: VideoProbe[];
  activeJobId: string | null;
  selectedSkillId: string | null;
  reloadingSkills: boolean;
  onSelectSkill: (skill: SkillManifest) => void;
  onSelectJob: (job: JobState) => void;
  onSelectThread: (thread: DirectorThread) => void;
  onNewSequence: () => void;
  onOpenLinkSkill: () => void;
  onReloadSkills: () => void;
  onTriggerUpload: () => void;
  onRemoveFile: (path: string) => void;
  libraryItems: LibraryItem[];
  onAttachProbe: (probe: VideoProbe) => void;
  onLibraryChanged: () => void;
}

const STYLE_FOR_SKILL: Record<string, string> = {
  velocity: 'velocity',
  smooth: 'smooth',
  cinematic: 'cinematic',
  'dark-psych': 'dark_psych',
  hype: 'hype',
  aesthetic: 'aesthetic',
  amv: 'anime',
  'meme-edit': 'meme',
  'story-edit': 'story',
  edit: 'velocity',
};

function skillIcon(id: string) {
  if (id.includes('reel')) return Film;
  if (id.includes('clean')) return Scissors;
  if (id.includes('caption')) return Captions;
  if (id.includes('match')) return Shuffle;
  return Layers;
}

export function Sidebar({
  skills,
  jobs,
  threads,
  activeThreadId,
  attachedFiles,
  activeJobId,
  selectedSkillId,
  reloadingSkills,
  onSelectSkill,
  onSelectJob,
  onSelectThread,
  onNewSequence,
  onOpenLinkSkill,
  onReloadSkills,
  onTriggerUpload,
  onRemoveFile,
  libraryItems,
  onAttachProbe,
  onLibraryChanged,
  onOpenMovieBox,
}: SidebarProps) {
  const categories = Array.from(new Set(skills.map((s) => s.category || 'Skills')));
  categories.sort((a, b) => (a === 'Seamless Edits' ? -1 : b === 'Seamless Edits' ? 1 : a.localeCompare(b)));
  return (
    <aside className="w-[264px] shrink-0 bg-[#141518] border-r border-[#2a2c31] flex flex-col min-h-0 select-none">
      {/* Bin Header */}
      <div className="h-9 px-3 border-b border-[#2B2E33] flex items-center justify-between">
        <span className="text-xs font-medium text-[#E8E6E1]">Project bin</span>
        <button
          onClick={onNewSequence}
          className="h-6 px-2 rounded-[2px] bg-[#22252A] hover:bg-[#2C3037] border border-[#2B2E33] text-[11px] text-[#E8E6E1] flex items-center gap-1 cursor-pointer"
        >
          <Plus className="w-3 h-3" />
          <span>New</span>
        </button>
      </div>

      <div className="flex-1 overflow-y-auto divide-y divide-[#2a2c31]">
        {/* Inbox: MovieBox grabs + links */}
        <InboxSection
          items={libraryItems}
          attachedFiles={attachedFiles}
          onAttach={onAttachProbe}
          onDetach={onRemoveFile}
          onChanged={onLibraryChanged}
          onOpenMovieBox={onOpenMovieBox}
        />

        {/* Skills Section */}
        <section className="p-2.5">
          <div className="flex items-center justify-between mb-2 px-1">
            <span className="text-[11px] font-medium text-[#93979F]">
              Skills ({skills.length})
            </span>
            <div className="flex items-center gap-1">
              <button
                onClick={onReloadSkills}
                disabled={reloadingSkills}
                title="Reload skills from disk"
                className="p-1 rounded-[2px] text-[#93979F] hover:text-[#E8E6E1] hover:bg-[#22252A] cursor-pointer"
              >
                <RefreshCw
                  className={`w-3 h-3 ${reloadingSkills ? 'animate-spin' : ''}`}
                />
              </button>
              <button
                onClick={onOpenLinkSkill}
                title="Link an external SKILL.md folder from your laptop"
                className="px-1.5 py-0.5 rounded-[2px] text-[11px] text-[#E5A00D] hover:bg-[#E5A00D]/12 flex items-center gap-1 cursor-pointer"
              >
                <FolderPlus className="w-3 h-3" />
                <span>Link</span>
              </button>
            </div>
          </div>

          <div className="space-y-2">
            {categories.map((cat) => (
            <div key={cat}>
            <p className="px-1 pb-1 text-[9.5px] uppercase tracking-[0.12em] text-[#5b5f68]">{cat}</p>
            <div className="space-y-0.5">
            {skills.filter((s) => (s.category || 'Skills') === cat).map((skill) => {
              const Icon = skillIcon(skill.id);
              const active = selectedSkillId === skill.id;
              const styleId = STYLE_FOR_SKILL[skill.id];
              return (
                <button
                  key={skill.id}
                  onClick={() => onSelectSkill(skill)}
                  className={`w-full text-left px-2 py-1.5 rounded-[3px] flex items-start gap-2 transition-colors cursor-pointer border ${
                    active
                      ? 'bg-[#E5A00D]/12 border-[#E5A00D]/40 text-[#E8E6E1]'
                      : 'border-transparent hover:bg-[#212429] text-[#C8C7C2]'
                  }`}
                >
                  {styleId ? (
                    <StylePreview id={styleId} className="w-3.5 h-[22px] shrink-0 mt-0.5 !rounded-[3px]" />
                  ) : (
                    <Icon
                      className={`w-3.5 h-3.5 mt-0.5 shrink-0 ${
                        active ? 'text-[#E5A00D]' : 'text-[#666B73]'
                      }`}
                    />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-1">
                      <span className="text-xs font-medium truncate">{skill.name}</span>
                    </div>
                    <span className="block font-mono text-[10.5px] text-[#848992] truncate">
                      {skill.slash_command}
                    </span>
                  </div>
                </button>
              );
            })}
            </div>
            </div>
            ))}
          </div>
        </section>

        {/* Media Clips Bin */}
        <section className="p-2.5">
          <div className="flex items-center justify-between mb-2 px-1">
            <span className="text-[11px] font-medium text-[#93979F]">
              Media clips ({attachedFiles.length})
            </span>
            <button
              onClick={onTriggerUpload}
              className="px-1.5 py-0.5 rounded-[2px] text-[11px] text-[#93979F] hover:text-[#E8E6E1] hover:bg-[#22252A] flex items-center gap-1 cursor-pointer"
            >
              <Upload className="w-3 h-3" />
              <span>Import</span>
            </button>
          </div>

          {attachedFiles.length === 0 ? (
            <button
              onClick={onTriggerUpload}
              className="w-full py-3 px-2 rounded-[3px] border border-dashed border-[#2B2E33] hover:border-[#464B55] text-[11px] text-[#666B73] hover:text-[#93979F] text-center cursor-pointer transition-colors"
            >
              Import footage or B-roll clips
            </button>
          ) : (
            <div className="space-y-1">
              {attachedFiles.map((f) => (
                <div
                  key={f.path}
                  className="px-2 py-1.5 rounded-[3px] bg-[#141517] border border-[#2B2E33] flex items-center justify-between gap-2 text-xs"
                >
                  <div className="min-w-0">
                    <p className="truncate text-[#E8E6E1] text-[11.5px]">{f.filename}</p>
                    <p className="font-mono text-[10px] text-[#666B73] tabular-nums">
                      {f.width}×{f.height} {f.duration_sec.toFixed(1)}s
                    </p>
                  </div>
                  <button
                    onClick={() => onRemoveFile(f.path)}
                    className="text-[11px] text-[#666B73] hover:text-[#E8E6E1] px-1 cursor-pointer"
                    title="Remove clip"
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        {/* Director Threads */}
        {threads.length > 0 && (
          <section className="p-2.5">
            <div className="flex items-center justify-between mb-2 px-1">
              <span className="text-[11px] font-medium text-[#93979F]">
                Edit Threads ({threads.length})
              </span>
              <MessageSquare className="w-3 h-3 text-[#666B73]" />
            </div>
            <div className="space-y-1">
              {threads.map((th) => {
                const isActive = activeThreadId === th.id;
                return (
                  <button
                    key={th.id}
                    onClick={() => onSelectThread(th)}
                    className={`w-full text-left px-2 py-1.5 rounded-[3px] border transition-colors cursor-pointer ${
                      isActive
                        ? 'bg-[#f0a81c]/12 border-[#f0a81c]/45 text-[#ecebe7]'
                        : 'border-transparent hover:bg-[#1E2024] text-[#93979F]'
                    }`}
                  >
                    <p className="text-xs font-medium truncate text-[#E8E6E1]">{th.title}</p>
                    <p className="text-[10px] font-mono text-[#6b6f78] truncate">
                      {th.selected_style ?? 'chat'} · {th.messages.length} msgs
                    </p>
                  </button>
                );
              })}
            </div>
          </section>
        )}

        {/* Sequences / Recent Runs */}
        <section className="p-2.5">
          <div className="flex items-center justify-between mb-2 px-1">
            <span className="text-[11px] font-medium text-[#93979F]">
              Sequences ({jobs.length})
            </span>
            <Clock className="w-3 h-3 text-[#666B73]" />
          </div>

          {jobs.length === 0 ? (
            <p className="px-1 text-[11px] text-[#666B73]">
              Rendered timelines appear here.
            </p>
          ) : (
            <div className="space-y-1">
              {jobs.map((job) => {
                const isActive = activeJobId === job.id;
                return (
                  <button
                    key={job.id}
                    onClick={() => onSelectJob(job)}
                    className={`w-full text-left px-2 py-1.5 rounded-[3px] border transition-colors cursor-pointer ${
                      isActive
                        ? 'bg-[#22252A] border-[#3A3E45] text-[#E8E6E1]'
                        : 'border-transparent hover:bg-[#1E2024] text-[#93979F]'
                    }`}
                  >
                    <div className="flex items-center gap-1.5">
                      {job.status === 'completed' ? (
                        <CheckCircle2 className="w-3 h-3 text-[#5DC284] shrink-0" />
                      ) : job.status === 'failed' ? (
                        <AlertCircle className="w-3 h-3 text-[#E06C75] shrink-0" />
                      ) : (
                        <Loader2 className="w-3 h-3 text-[#E5A00D] animate-spin shrink-0" />
                      )}
                      <span className="text-xs font-medium truncate text-[#E8E6E1]">
                        {job.timeline?.name || job.skill_name}
                      </span>
                    </div>
                    <div className="flex items-center justify-between mt-0.5 pl-4 text-[10.5px] font-mono text-[#666B73] tabular-nums">
                      <span className="truncate">{job.skill_id}</span>
                      <span>{job.elapsed_sec.toFixed(1)}s</span>
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </section>
      </div>
    </aside>
  );
}
