import {
  CheckCircle2,
  Clock,
  Cpu,
  FolderPlus,
  Loader2,
  Plus,
  PlugZap,
  RefreshCw,
  Scissors,
  Sparkles,
  XCircle,
} from 'lucide-react';
import type { BridgeStatus, JobState, SkillManifest } from '../types';
import { formatSeconds } from '../api';

interface SidebarProps {
  skills: SkillManifest[];
  jobs: JobState[];
  activeJobId: string | null;
  selectedSkillId: string | null;
  bridgeStatus: BridgeStatus;
  reloadingSkills: boolean;
  onSelectSkill: (skill: SkillManifest) => void;
  onSelectJob: (job: JobState) => void;
  onNewChat: () => void;
  onOpenLinkSkill: () => void;
  onReloadSkills: () => void;
}

export function Sidebar({
  skills,
  jobs,
  activeJobId,
  selectedSkillId,
  bridgeStatus,
  reloadingSkills,
  onSelectSkill,
  onSelectJob,
  onNewChat,
  onOpenLinkSkill,
  onReloadSkills,
}: SidebarProps) {
  const connected = bridgeStatus.connected_clients > 0;

  return (
    <aside className="w-[292px] shrink-0 h-full bg-[#101218] border-r border-[#1f2330] flex flex-col select-none">
      {/* Brand Header */}
      <div className="px-4 py-3.5 border-b border-[#1f2330] flex items-center justify-between">
        <div className="flex items-center gap-2.5 min-w-0">
          <div className="w-8 h-8 rounded-lg bg-gradient-to-br from-indigo-500 via-violet-500 to-fuchsia-500 flex items-center justify-center shadow-lg shadow-indigo-500/20 shrink-0">
            <Scissors className="w-4 h-4 text-white" />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span className="font-semibold text-[15px] tracking-tight text-zinc-100">
                CutCraft
              </span>
              <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-orange-500/12 border border-orange-500/30 text-[10px] font-medium text-orange-300">
                <Cpu className="w-2.5 h-2.5" />
                Rust Engine
              </span>
            </div>
            <p className="text-[11px] text-zinc-500 truncate">NLE Timeline Companion</p>
          </div>
        </div>
        <button
          onClick={onNewChat}
          title="New Edit Session"
          className="p-1.5 rounded-md bg-[#181b25] hover:bg-[#222636] border border-[#262b3d] text-zinc-300 hover:text-white transition-colors cursor-pointer"
        >
          <Plus className="w-4 h-4" />
        </button>
      </div>

      {/* Scrollable Body */}
      <div className="flex-1 overflow-y-auto px-3 py-3.5 space-y-5">
        {/* Quick Tools / Skills */}
        <section>
          <div className="flex items-center justify-between px-1 mb-2">
            <div className="flex items-center gap-1.5">
              <Sparkles className="w-3.5 h-3.5 text-indigo-400" />
              <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
                Quick Tools
              </span>
              <span className="text-[10px] text-zinc-600 tabular-nums">({skills.length})</span>
            </div>
            <div className="flex items-center gap-1">
              <button
                onClick={onReloadSkills}
                disabled={reloadingSkills}
                title="Reload Skills"
                className="p-1 rounded hover:bg-[#1c202e] text-zinc-400 hover:text-zinc-200 transition-colors cursor-pointer disabled:opacity-50"
              >
                <RefreshCw
                  className={`w-3.5 h-3.5 ${reloadingSkills ? 'animate-spin text-indigo-400' : ''}`}
                />
              </button>
            </div>
          </div>

          <div className="space-y-1.5">
            {skills.length === 0 ? (
              <div className="rounded-lg border border-dashed border-[#252a3b] bg-[#131620]/60 p-3 text-center text-xs text-zinc-500">
                No skills discovered yet. Link a skill folder below.
              </div>
            ) : (
              skills.map((skill) => {
                const isSelected = selectedSkillId === skill.id;
                return (
                  <button
                    key={skill.id}
                    onClick={() => onSelectSkill(skill)}
                    className={`w-full text-left rounded-lg p-2.5 border transition-all cursor-pointer group ${
                      isSelected
                        ? 'bg-indigo-500/12 border-indigo-500/50 shadow-sm shadow-indigo-500/10'
                        : 'bg-[#141720] border-[#1f2433] hover:bg-[#191d29] hover:border-[#2d344a]'
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2 mb-1">
                      <span className="text-[12.5px] font-medium text-zinc-100 truncate group-hover:text-white">
                        {skill.name}
                      </span>
                      <span
                        className={`shrink-0 font-mono text-[10px] px-1.5 py-0.5 rounded border ${
                          isSelected
                            ? 'bg-indigo-500/20 border-indigo-400/40 text-indigo-200'
                            : 'bg-[#0e1017] border-[#262b3d] text-indigo-300/90'
                        }`}
                      >
                        {skill.slash_command}
                      </span>
                    </div>
                    <p className="text-[11px] text-zinc-400 line-clamp-2 leading-snug">
                      {skill.description}
                    </p>
                  </button>
                );
              })
            )}
          </div>

          {/* Link Skill Folder Button */}
          <button
            onClick={onOpenLinkSkill}
            className="mt-2.5 w-full flex items-center justify-center gap-1.5 px-3 py-2 rounded-lg border border-dashed border-[#2c334a] hover:border-indigo-500/50 bg-[#131620] hover:bg-indigo-500/8 text-xs font-medium text-zinc-300 hover:text-indigo-200 transition-colors cursor-pointer"
          >
            <FolderPlus className="w-3.5 h-3.5 text-indigo-400" />
            <span>+ Link Skill Folder</span>
          </button>
        </section>

        {/* Recent Jobs */}
        <section>
          <div className="flex items-center justify-between px-1 mb-2">
            <div className="flex items-center gap-1.5">
              <Clock className="w-3.5 h-3.5 text-zinc-400" />
              <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
                Recent Jobs
              </span>
            </div>
            <span className="text-[10px] text-zinc-600 tabular-nums">{jobs.length}</span>
          </div>

          <div className="space-y-1">
            {jobs.length === 0 ? (
              <div className="px-2 py-3 text-[11px] text-zinc-500 italic">
                Run a skill to see job history here.
              </div>
            ) : (
              jobs.map((job) => {
                const isActive = activeJobId === job.id;
                return (
                  <button
                    key={job.id}
                    onClick={() => onSelectJob(job)}
                    className={`w-full text-left rounded-lg px-2.5 py-2 border transition-colors cursor-pointer ${
                      isActive
                        ? 'bg-[#1a1f2e] border-indigo-500/45'
                        : 'bg-transparent border-transparent hover:bg-[#151822] hover:border-[#232838]'
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2 mb-0.5">
                      <div className="flex items-center gap-1.5 min-w-0">
                        {job.status === 'running' || job.status === 'queued' ? (
                          <Loader2 className="w-3 h-3 text-amber-400 animate-spin shrink-0" />
                        ) : job.status === 'completed' ? (
                          <CheckCircle2 className="w-3 h-3 text-emerald-400 shrink-0" />
                        ) : (
                          <XCircle className="w-3 h-3 text-rose-400 shrink-0" />
                        )}
                        <span className="text-[11.5px] font-medium text-zinc-200 truncate">
                          {job.skill_name}
                        </span>
                      </div>
                      <span className="text-[10px] font-mono text-zinc-500 tabular-nums shrink-0">
                        {formatSeconds(job.elapsed_sec)}
                      </span>
                    </div>
                    <p className="text-[11px] text-zinc-500 truncate pl-4.5">
                      {job.prompt || 'Untitled edit'}
                    </p>
                  </button>
                );
              })
            )}
          </div>
        </section>
      </div>

      {/* Premiere Bridge Status Pill */}
      <div className="p-3 border-t border-[#1f2330] bg-[#0d0f15]">
        <div
          title={bridgeStatus.last_event ?? 'Premiere Pro UXP WebSocket Bridge'}
          className={`flex items-center justify-between gap-2 px-3 py-2 rounded-lg border ${
            connected
              ? 'bg-emerald-500/10 border-emerald-500/30'
              : 'bg-[#141720] border-[#232838]'
          }`}
        >
          <div className="flex items-center gap-2 min-w-0">
            <div className="relative flex items-center justify-center shrink-0">
              <span
                className={`w-2 h-2 rounded-full ${
                  connected ? 'bg-emerald-400' : 'bg-zinc-600'
                }`}
              />
              {connected && (
                <span className="absolute w-2 h-2 rounded-full bg-emerald-400 animate-ping opacity-75" />
              )}
            </div>
            <div className="min-w-0">
              <div className="flex items-center gap-1 text-[11.5px] font-medium text-zinc-200">
                <PlugZap className="w-3 h-3 text-indigo-400 shrink-0" />
                <span className="truncate">Premiere Bridge</span>
              </div>
              <div className="text-[10px] text-zinc-400 truncate">
                {connected
                  ? `${bridgeStatus.connected_clients} UXP panel${bridgeStatus.connected_clients > 1 ? 's' : ''} live`
                  : 'Waiting for UXP panel'}
              </div>
            </div>
          </div>
          <span
            className={`text-[10px] font-mono px-1.5 py-0.5 rounded shrink-0 ${
              connected
                ? 'bg-emerald-500/20 text-emerald-300'
                : 'bg-zinc-800 text-zinc-400'
            }`}
          >
            {bridgeStatus.connected_clients}
          </span>
        </div>
      </div>
    </aside>
  );
}
