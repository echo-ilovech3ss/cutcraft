import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Clapperboard,
  Film,
  Scissors,
  Sparkles,
  Wand2,
} from 'lucide-react';
import { api, extractMediaUrls } from './api';
import type {
  AppConfig,
  BridgeStatus,
  JobState,
  SkillManifest,
  VideoProbe,
} from './types';
import { Sidebar } from './components/Sidebar';
import { TopBar } from './components/TopBar';
import { SettingsModal } from './components/SettingsModal';
import { LinkSkillModal } from './components/LinkSkillModal';
import { WorkflowProgressCard } from './components/WorkflowProgressCard';
import { TimelinePreview } from './components/TimelinePreview';
import { ExportBar } from './components/ExportBar';
import { Composer } from './components/Composer';

const QUICK_PROMPTS = [
  {
    label: 'Recreate an Instagram Reel with /reel-recreate',
    slash: '/reel-recreate',
    template: 'Recreate the pacing, cuts, and motion keyframes from this Instagram Reel: ',
    icon: Film,
  },
  {
    label: 'Remove silences with /smart-clean',
    slash: '/smart-clean',
    template: 'Remove dead silences and tighten pacing across my attached footage',
    icon: Scissors,
  },
  {
    label: 'Build a Craftee Films storyboard timeline with /craftee-flims',
    slash: '/craftee-flims',
    template: 'Build a Craftee Films high-retention Roblox storyboard timeline for: ',
    icon: Clapperboard,
  },
];

export default function App() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [skills, setSkills] = useState<SkillManifest[]>([]);
  const [jobs, setJobs] = useState<JobState[]>([]);
  const [activeJob, setActiveJob] = useState<JobState | null>(null);
  const [bridgeStatus, setBridgeStatus] = useState<BridgeStatus>({
    connected_clients: 0,
    last_event: null,
  });

  // Composer state
  const [selectedSkill, setSelectedSkill] = useState<SkillManifest | null>(null);
  const [message, setMessage] = useState('');
  const [attachedFiles, setAttachedFiles] = useState<VideoProbe[]>([]);
  const [submitting, setSubmitting] = useState(false);
  const [runError, setRunError] = useState<string | null>(null);

  // Modals & UI actions
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [linkSkillOpen, setLinkSkillOpen] = useState(false);
  const [reloadingSkills, setReloadingSkills] = useState(false);
  const [savingModel, setSavingModel] = useState(false);

  const feedBottomRef = useRef<HTMLDivElement>(null);

  const upsertJob = useCallback((updated: JobState) => {
    setActiveJob((curr) => (curr?.id === updated.id ? updated : curr));
    setJobs((prev) => {
      const idx = prev.findIndex((j) => j.id === updated.id);
      if (idx === -1) return [updated, ...prev];
      const next = [...prev];
      next[idx] = updated;
      return next;
    });
  }, []);

  // Initial data load
  useEffect(() => {
    let mounted = true;
    const boot = async () => {
      try {
        const [cfg, skillList, jobList, bridge] = await Promise.all([
          api.getConfig(),
          api.listSkills(),
          api.listJobs(),
          api.getPremiereStatus().catch(() => ({ connected_clients: 0, last_event: null })),
        ]);
        if (!mounted) return;
        setConfig(cfg);
        setSkills(skillList);
        setJobs(jobList);
        setBridgeStatus(bridge);
      } catch (err) {
        console.error('CutCraft init error:', err);
      }
    };
    boot();
    return () => {
      mounted = false;
    };
  }, []);

  // Poll Premiere Bridge status every 3s
  useEffect(() => {
    let active = true;
    const poll = async () => {
      try {
        const st = await api.getPremiereStatus();
        if (active) setBridgeStatus(st);
      } catch {
        // ignore transient polling errors
      }
    };
    const timer = window.setInterval(poll, 3000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  // Stream live updates via WebSocket + 1.2s fallback polling while active job is running
  const activeJobId = activeJob?.id ?? null;
  const activeJobRunning =
    activeJob?.status === 'running' || activeJob?.status === 'queued';

  useEffect(() => {
    if (!activeJobId || !activeJobRunning) return;

    let closed = false;
    let ws: WebSocket | null = null;

    try {
      ws = new WebSocket(api.jobWsUrl(activeJobId));
      ws.onmessage = (event) => {
        if (closed) return;
        try {
          const parsed = JSON.parse(event.data) as JobState;
          if (parsed && parsed.id) {
            upsertJob(parsed);
          }
        } catch {
          // ignore malformed frames
        }
      };
    } catch {
      // fallback polling below handles updates
    }

    const pollTimer = window.setInterval(async () => {
      if (closed) return;
      try {
        const fresh = await api.getJob(activeJobId);
        if (!closed) {
          upsertJob(fresh);
        }
      } catch {
        // ignore transient errors
      }
    }, 1200);

    return () => {
      closed = true;
      window.clearInterval(pollTimer);
      if (ws) {
        try {
          ws.close();
        } catch {
          // ignore
        }
      }
    };
  }, [activeJobId, activeJobRunning, upsertJob]);

  const handleSelectModel = async (modelId: string) => {
    if (!config) return;
    setSavingModel(true);
    try {
      const updated = await api.updateConfig({
        ...config,
        active_model_id: modelId,
      });
      setConfig(updated);
    } catch (err) {
      console.error('Failed to switch model:', err);
    } finally {
      setSavingModel(false);
    }
  };

  const handleSaveSettings = async (updatedCfg: AppConfig) => {
    const saved = await api.updateConfig(updatedCfg);
    setConfig(saved);
    const refreshed = await api.listSkills();
    setSkills(refreshed);
  };

  const handleReloadSkills = async () => {
    setReloadingSkills(true);
    try {
      const refreshed = await api.reloadSkills();
      setSkills(refreshed);
    } catch (err) {
      console.error('Failed to reload skills:', err);
    } finally {
      setReloadingSkills(false);
    }
  };

  const handleAddSkillPath = async (path: string) => {
    const refreshed = await api.addSkillPath(path);
    setSkills(refreshed);
    const cfg = await api.getConfig();
    setConfig(cfg);
  };

  const handleSelectSidebarSkill = (skill: SkillManifest) => {
    setSelectedSkill(skill);
  };

  const handleQuickPrompt = (slash: string, template: string) => {
    const matched = skills.find(
      (s) =>
        s.slash_command.toLowerCase() === slash.toLowerCase() ||
        s.id.toLowerCase().includes(slash.slice(1).toLowerCase())
    );
    if (matched) {
      setSelectedSkill(matched);
      setMessage(template);
    } else {
      setMessage(`${slash} ${template}`);
    }
  };

  const handleSubmitJob = async () => {
    const trimmed = message.trim();
    if (!trimmed && !selectedSkill && attachedFiles.length === 0) return;

    setSubmitting(true);
    setRunError(null);

    const mediaUrls = extractMediaUrls(trimmed);
    const localFiles = attachedFiles.map((f) => f.path);
    const finalMessage =
      trimmed ||
      (selectedSkill
        ? `Run ${selectedSkill.slash_command}`
        : 'Edit my attached footage');

    try {
      const created = await api.runJob({
        message: finalMessage,
        skill_id: selectedSkill?.id ?? null,
        model: config?.active_model_id ?? null,
        media_urls: mediaUrls,
        local_files: localFiles,
      });

      setActiveJob(created);
      setJobs((prev) => [created, ...prev.filter((j) => j.id !== created.id)]);
      setMessage('');
      setAttachedFiles([]);
      setTimeout(() => {
        feedBottomRef.current?.scrollIntoView({ behavior: 'smooth' });
      }, 60);
    } catch (err) {
      setRunError(err instanceof Error ? err.message : 'Failed to start job');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="h-screen w-screen overflow-hidden flex bg-[#0b0c10] text-zinc-100">
      {/* Left Sidebar */}
      <Sidebar
        skills={skills}
        jobs={jobs}
        activeJobId={activeJob?.id ?? null}
        selectedSkillId={selectedSkill?.id ?? null}
        bridgeStatus={bridgeStatus}
        reloadingSkills={reloadingSkills}
        onSelectSkill={handleSelectSidebarSkill}
        onSelectJob={(job) => {
          setActiveJob(job);
          setRunError(null);
        }}
        onNewChat={() => {
          setActiveJob(null);
          setRunError(null);
        }}
        onOpenLinkSkill={() => setLinkSkillOpen(true)}
        onReloadSkills={handleReloadSkills}
      />

      {/* Main Workspace */}
      <div className="flex-1 min-w-0 h-full flex flex-col bg-[#0b0c10]">
        <TopBar
          config={config}
          savingModel={savingModel}
          onSelectModel={handleSelectModel}
          onOpenSettings={() => setSettingsOpen(true)}
        />

        {/* Chat & Workflow Feed */}
        <main className="flex-1 overflow-y-auto px-4 sm:px-6 py-6">
          <div className="max-w-4xl mx-auto">
            {runError && (
              <div className="mb-4 rounded-xl bg-rose-500/10 border border-rose-500/35 px-4 py-3 text-xs text-rose-200">
                {runError}
              </div>
            )}

            {!activeJob ? (
              /* Empty Hero State */
              <div className="min-h-[62vh] flex flex-col items-center justify-center text-center py-10">
                <div className="w-14 h-14 rounded-2xl bg-gradient-to-br from-indigo-500/25 via-violet-500/20 to-fuchsia-500/20 border border-indigo-400/30 flex items-center justify-center mb-5 shadow-xl shadow-indigo-500/10">
                  <Wand2 className="w-7 h-7 text-indigo-300" />
                </div>

                <div className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-[#141722] border border-[#242a3d] text-[11px] text-indigo-300 mb-3">
                  <Sparkles className="w-3 h-3" />
                  <span>Deterministic Rust NLE Engine + Drop-in Skills</span>
                </div>

                <h1 className="text-2xl sm:text-3xl font-semibold tracking-tight text-zinc-50 mb-2">
                  What are we cutting today?
                </h1>
                <p className="text-sm text-zinc-400 max-w-lg leading-relaxed mb-8">
                  Paste an Instagram Reel, YouTube, or TikTok link, attach raw footage, or invoke a{' '}
                  <span className="font-mono text-indigo-300">/skill</span> to generate frame-accurate
                  Premiere Pro XML, OTIO, and SRT timelines.
                </p>

                {/* Quick-Prompt Chips */}
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 w-full max-w-3xl text-left">
                  {QUICK_PROMPTS.map((chip) => {
                    const Icon = chip.icon;
                    return (
                      <button
                        key={chip.slash}
                        onClick={() => handleQuickPrompt(chip.slash, chip.template)}
                        className="group rounded-xl bg-[#11141d] hover:bg-[#161a26] border border-[#222738] hover:border-indigo-500/50 p-3.5 transition-all cursor-pointer flex flex-col justify-between gap-2.5 shadow-sm"
                      >
                        <div className="flex items-center justify-between">
                          <div className="w-7 h-7 rounded-lg bg-indigo-500/12 border border-indigo-500/25 flex items-center justify-center group-hover:bg-indigo-500/20 transition-colors">
                            <Icon className="w-3.5 h-3.5 text-indigo-300" />
                          </div>
                          <span className="font-mono text-[10.5px] text-indigo-300/90 bg-[#0b0d14] border border-[#252b3d] px-1.5 py-0.5 rounded">
                            {chip.slash}
                          </span>
                        </div>
                        <p className="text-xs font-medium text-zinc-200 group-hover:text-white leading-snug">
                          {chip.label}
                        </p>
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : (
              /* Active Job Workflow, Timeline Preview & Export Bar */
              <div className="space-y-4 pb-4">
                <WorkflowProgressCard job={activeJob} />

                {activeJob.timeline && (
                  <div className="pl-0 sm:pl-11 space-y-3">
                    <TimelinePreview
                      key={activeJob.timeline.id}
                      timeline={activeJob.timeline}
                    />
                  </div>
                )}

                {activeJob.exports && (
                  <div className="pl-0 sm:pl-11">
                    <ExportBar jobId={activeJob.id} exports={activeJob.exports} />
                  </div>
                )}

                <div ref={feedBottomRef} />
              </div>
            )}
          </div>
        </main>

        {/* Bottom Composer */}
        <Composer
          skills={skills}
          selectedSkill={selectedSkill}
          message={message}
          attachedFiles={attachedFiles}
          submitting={submitting}
          onMessageChange={setMessage}
          onSelectSkill={setSelectedSkill}
          onAttachFiles={(files) =>
            setAttachedFiles((prev) => {
              const seen = new Set(prev.map((f) => f.path));
              return [...prev, ...files.filter((f) => !seen.has(f.path))];
            })
          }
          onRemoveFile={(path) =>
            setAttachedFiles((prev) => prev.filter((f) => f.path !== path))
          }
          onSubmit={handleSubmitJob}
        />
      </div>

      {/* Modals */}
      <SettingsModal
        open={settingsOpen}
        config={config}
        onClose={() => setSettingsOpen(false)}
        onSave={handleSaveSettings}
      />

      <LinkSkillModal
        open={linkSkillOpen}
        existingPaths={config?.extra_skill_dirs ?? []}
        onClose={() => setLinkSkillOpen(false)}
        onAddPath={handleAddSkillPath}
      />
    </div>
  );
}
