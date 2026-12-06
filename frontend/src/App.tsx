import { useCallback, useEffect, useRef, useState } from 'react';
import { api, extractMediaUrls } from './api';
import type {
  AppConfig,
  BridgeStatus,
  JobState,
  SelectedTimelineItem,
  SkillManifest,
  UsageBudget,
  UsageSnapshot,
  VideoProbe,
} from './types';
import { TopBar } from './components/TopBar';
import { Sidebar } from './components/Sidebar';
import { ProgramMonitor } from './components/ProgramMonitor';
import { DirectorPanel } from './components/DirectorPanel';
import { TimelineDeck } from './components/TimelineDeck';
import { SettingsModal } from './components/SettingsModal';
import { LinkSkillModal } from './components/LinkSkillModal';
import { UsageModal } from './components/UsageModal';

export default function App() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [skills, setSkills] = useState<SkillManifest[]>([]);
  const [jobs, setJobs] = useState<JobState[]>([]);
  const [activeJob, setActiveJob] = useState<JobState | null>(null);
  const [bridgeStatus, setBridgeStatus] = useState<BridgeStatus>({
    connected_clients: 0,
    last_event: null,
  });
  const [usage, setUsage] = useState<UsageSnapshot | null>(null);

  // Workstation transport & selection state
  const [playheadSec, setPlayheadSec] = useState(0);
  const [selectedItem, setSelectedItem] = useState<SelectedTimelineItem | null>(null);

  // Composer state
  const [selectedSkill, setSelectedSkill] = useState<SkillManifest | null>(null);
  const [message, setMessage] = useState('');
  const [attachedFiles, setAttachedFiles] = useState<VideoProbe[]>([]);
  const [submitting, setSubmitting] = useState(false);
  const [runError, setRunError] = useState<string | null>(null);

  // Modals & UI actions
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [usageOpen, setUsageOpen] = useState(false);
  const [linkSkillOpen, setLinkSkillOpen] = useState(false);
  const [reloadingSkills, setReloadingSkills] = useState(false);
  const [savingModel, setSavingModel] = useState(false);

  const fileInputRef = useRef<HTMLInputElement>(null);

  const upsertJob = useCallback((updated: JobState) => {
    setActiveJob((curr) => (curr?.id === updated.id ? updated : curr));
    setJobs((prev) => {
      const idx = prev.findIndex((j) => j.id === updated.id);
      if (idx === -1) return [updated, ...prev];
      const next = [...prev];
      next[idx] = updated;
      return next;
    });
    if (updated.status === 'completed' || updated.status === 'failed') {
      void api.getUsage().then(setUsage).catch(() => {});
    }
  }, []);

  const refreshUsage = useCallback(async () => {
    try {
      setUsage(await api.getUsage());
    } catch {
      // ignore transient errors
    }
  }, []);

  // Initial load
  useEffect(() => {
    let mounted = true;
    const boot = async () => {
      try {
        const [cfg, skillList, jobList, bridge, usageSnap] = await Promise.all([
          api.getConfig(),
          api.listSkills(),
          api.listJobs(),
          api.getPremiereStatus().catch(() => ({ connected_clients: 0, last_event: null })),
          api.getUsage().catch(() => null),
        ]);
        if (!mounted) return;
        setConfig(cfg);
        setSkills(skillList);
        setJobs(jobList);
        if (jobList.length > 0) {
          setActiveJob(jobList[0]);
        }
        setBridgeStatus(bridge);
        setUsage(usageSnap);
      } catch (err) {
        console.error('CutCraft init error:', err);
      }
    };
    boot();
    return () => {
      mounted = false;
    };
  }, []);

  // Poll Premiere Pro bridge status every 3s
  useEffect(() => {
    let active = true;
    const timer = window.setInterval(async () => {
      try {
        const st = await api.getPremiereStatus();
        if (active) setBridgeStatus(st);
      } catch {
        // ignore transient poll failures
      }
    }, 3000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  // Live WebSocket + fallback polling while active job runs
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
          if (parsed?.id) upsertJob(parsed);
        } catch {
          // ignore malformed frames
        }
      };
    } catch {
      // fallback polling handles updates
    }

    const pollTimer = window.setInterval(async () => {
      if (closed) return;
      try {
        const fresh = await api.getJob(activeJobId);
        if (!closed) upsertJob(fresh);
      } catch {
        // ignore
      }
    }, 1000);

    return () => {
      closed = true;
      window.clearInterval(pollTimer);
      try {
        ws?.close();
      } catch {
        // ignore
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
      setSkills(await api.reloadSkills());
    } finally {
      setReloadingSkills(false);
    }
  };

  const handleAddSkillPath = async (path: string) => {
    const refreshed = await api.addSkillPath(path);
    setSkills(refreshed);
    setConfig(await api.getConfig());
  };

  const handleFileInputChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const list = e.target.files ? Array.from(e.target.files) : [];
    e.target.value = '';
    if (list.length === 0) return;
    setRunError(null);
    try {
      const uploaded = await api.uploadFiles(list);
      setAttachedFiles((prev) => {
        const seen = new Set(prev.map((f) => f.path));
        return [...prev, ...uploaded.filter((f) => !seen.has(f.path))];
      });
    } catch (err) {
      setRunError(err instanceof Error ? err.message : 'Media upload failed');
    }
  };

  const handleQuickStart = (slash: string, template: string) => {
    const matched = skills.find(
      (s) =>
        s.slash_command.toLowerCase() === slash.toLowerCase() ||
        s.id.toLowerCase().includes(slash.slice(1).toLowerCase())
    );
    if (matched) setSelectedSkill(matched);
    setMessage(template);
  };

  const handleSubmitJob = async () => {
    const trimmed = message.trim();
    if (!trimmed && !selectedSkill && attachedFiles.length === 0) return;

    setSubmitting(true);
    setRunError(null);
    setSelectedItem(null);
    setPlayheadSec(0);

    const mediaUrls = extractMediaUrls(trimmed);
    const localFiles = attachedFiles.map((f) => f.path);
    const finalMessage =
      trimmed ||
      (selectedSkill
        ? `Run ${selectedSkill.slash_command}`
        : 'Build a Premiere Pro timeline from attached footage');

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
    } catch (err) {
      setRunError(err instanceof Error ? err.message : 'Failed to start job');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="h-screen w-screen overflow-hidden flex flex-col bg-[#141517] text-[#E8E6E1]">
      {/* Hidden shared media + subtitle/lyric upload input */}
      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept="video/*,audio/*,image/*,.srt,.vtt,.lrc"
        onChange={handleFileInputChange}
        className="hidden"
      />

      {/* Top Transport & Model Bar */}
      <TopBar
        config={config}
        activeJob={activeJob}
        bridgeStatus={bridgeStatus}
        usage={usage}
        savingModel={savingModel}
        onSelectModel={handleSelectModel}
        onOpenSettings={() => setSettingsOpen(true)}
        onOpenUsage={() => {
          void refreshUsage();
          setUsageOpen(true);
        }}
      />

      {/* Middle 3-Pane NLE Suite */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        <Sidebar
          skills={skills}
          jobs={jobs}
          attachedFiles={attachedFiles}
          activeJobId={activeJob?.id ?? null}
          selectedSkillId={selectedSkill?.id ?? null}
          reloadingSkills={reloadingSkills}
          onSelectSkill={(s) => setSelectedSkill(s)}
          onSelectJob={(job) => {
            setActiveJob(job);
            setSelectedItem(null);
            setPlayheadSec(0);
            setRunError(null);
          }}
          onNewSequence={() => {
            setActiveJob(null);
            setSelectedItem(null);
            setPlayheadSec(0);
            setRunError(null);
          }}
          onOpenLinkSkill={() => setLinkSkillOpen(true)}
          onReloadSkills={handleReloadSkills}
          onTriggerUpload={() => fileInputRef.current?.click()}
          onRemoveFile={(path) =>
            setAttachedFiles((prev) => prev.filter((f) => f.path !== path))
          }
        />

        <ProgramMonitor
          activeJob={activeJob}
          playheadSec={playheadSec}
          onSeek={setPlayheadSec}
          onQuickStart={handleQuickStart}
          onTriggerUpload={() => fileInputRef.current?.click()}
        />

        <DirectorPanel
          skills={skills}
          activeJob={activeJob}
          selectedItem={selectedItem}
          selectedSkill={selectedSkill}
          message={message}
          attachedFiles={attachedFiles}
          submitting={submitting}
          runError={runError}
          onMessageChange={setMessage}
          onSelectSkill={setSelectedSkill}
          onTriggerUpload={() => fileInputRef.current?.click()}
          onRemoveFile={(path) =>
            setAttachedFiles((prev) => prev.filter((f) => f.path !== path))
          }
          onSubmit={handleSubmitJob}
        />
      </div>

      {/* Bottom Docked Full-Width Multi-Track Timeline Deck */}
      <TimelineDeck
        timeline={activeJob?.timeline ?? null}
        playheadSec={playheadSec}
        selected={selectedItem}
        onSeek={setPlayheadSec}
        onSelect={setSelectedItem}
      />

      {/* Universal Model & Endpoint Settings Modal */}
      <SettingsModal
        open={settingsOpen}
        config={config}
        onClose={() => {
          setSettingsOpen(false);
          void refreshUsage();
        }}
        onSave={handleSaveSettings}
      />

      {/* Usage Meter Modal */}
      <UsageModal
        open={usageOpen}
        usage={usage}
        onClose={() => setUsageOpen(false)}
        onRefresh={refreshUsage}
        onUpdateBudget={async (b: UsageBudget) => {
          setUsage(await api.setUsageBudget(b));
        }}
        onReset={async () => {
          setUsage(await api.resetUsage());
        }}
      />

      {/* External Skill Folder Linker */}
      <LinkSkillModal
        open={linkSkillOpen}
        existingPaths={config?.extra_skill_dirs ?? []}
        onClose={() => setLinkSkillOpen(false)}
        onAddPath={handleAddSkillPath}
      />
    </div>
  );
}
