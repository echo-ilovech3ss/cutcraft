import { useCallback, useEffect, useRef, useState } from 'react';
import { api, extractMediaUrls } from './api';
import type {
  AppConfig,
  BridgeStatus,
  DirectorThread,
  EditStyle,
  JobState,
  LibraryItem,
  ReferenceRecord,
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
import { MovieBoxBrowser } from './components/MovieBoxBrowser';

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

  // Seamless edit controls + MovieBox inbox + Conversational Director Threads
  const [styles, setStyles] = useState<EditStyle[]>([]);
  const [selectedStyle, setSelectedStyle] = useState<string | null>(null);
  const [musicUrl, setMusicUrl] = useState('');
  const [durationSec, setDurationSec] = useState<number | null>(null);
  const [captionsText, setCaptionsText] = useState('');
  const [library, setLibrary] = useState<LibraryItem[]>([]);
  const [threads, setThreads] = useState<DirectorThread[]>([]);
  const [activeThread, setActiveThread] = useState<DirectorThread | null>(null);
  const [renderingFinal, setRenderingFinal] = useState<string | null>(null);
  const [reference, setReference] = useState<ReferenceRecord | null>(null);
  const [referenceRegistering, setReferenceRegistering] = useState(false);
  const [referenceError, setReferenceError] = useState<string | null>(null);
  const seenReady = useRef<Set<string> | null>(null);

  // Modals & UI actions
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [usageOpen, setUsageOpen] = useState(false);
  const [linkSkillOpen, setLinkSkillOpen] = useState(false);
  const [movieboxOpen, setMovieboxOpen] = useState(() => new URLSearchParams(window.location.search).has('moviebox'));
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

  // Specialists are steps the conductor calls, and the bible is prompt knowledge. Neither is runnable.
  const visibleSkills = skills.filter((s) => s.role !== 'specialist' && s.role !== 'bible');

  // Poll the reference until analysis finishes or fails.
  const referenceId = reference?.id ?? null;
  const referenceStatus = reference?.status ?? null;
  useEffect(() => {
    if (!referenceId || referenceStatus === 'ready' || referenceStatus === 'failed') return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      api
        .getReference(referenceId)
        .then((rec) => {
          if (!cancelled) setReference((cur) => (cur?.id === rec.id ? rec : cur));
        })
        .catch(() => undefined);
    }, 1500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [referenceId, referenceStatus]);

  // Initial load
  useEffect(() => {
    let mounted = true;
    const boot = async () => {
      try {
        const [cfg, skillList, jobList, bridge, usageSnap, styleList, threadList] = await Promise.all([
          api.getConfig(),
          api.listSkills(),
          api.listJobs(),
          api.getPremiereStatus().catch(() => ({ connected_clients: 0, last_event: null })),
          api.getUsage().catch(() => null),
          api.listStyles().catch(() => [] as EditStyle[]),
          api.listThreads().catch(() => [] as DirectorThread[]),
        ]);
        if (!mounted) return;
        setStyles(styleList);
        setThreads(threadList);
        setConfig(cfg);
        setSkills(skillList);
        setJobs(jobList);
        const params = new URLSearchParams(window.location.search);
        const startNew = params.has('new');
        const targetThreadId = params.get('thread');
        if (targetThreadId) {
          const targetTh = threadList.find((t) => t.id === targetThreadId);
          if (targetTh) {
            setActiveThread(targetTh);
            if (targetTh.active_job_id) {
              setActiveJob(jobList.find((j) => j.id === targetTh.active_job_id) ?? null);
            }
          }
        } else if (!startNew && jobList.length > 0) {
          setActiveJob(jobList[0]);
          const matchedThread = threadList.find((t) => t.active_job_id === jobList[0].id);
          if (matchedThread) setActiveThread(matchedThread);
        } else if (!startNew && threadList.length > 0) {
          setActiveThread(threadList[0]);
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

  // MovieBox / link inbox: poll fast while something downloads, auto-attach fresh arrivals
  const refreshLibrary = useCallback(async () => {
    try {
      const items = await api.listLibrary();
      setLibrary(items);
      const readyNow = items.filter((i) => i.status === 'ready' && i.probe);
      if (seenReady.current === null) {
        seenReady.current = new Set(readyNow.map((i) => i.id));
        return items;
      }
      const fresh = readyNow.filter((i) => !seenReady.current!.has(i.id));
      fresh.forEach((i) => seenReady.current!.add(i.id));
      if (fresh.length) {
        setAttachedFiles((prev) => {
          const have = new Set(prev.map((f) => f.path));
          return [...prev, ...fresh.map((i) => i.probe!).filter((p) => !have.has(p.path))];
        });
      }
      return items;
    } catch {
      return null;
    }
  }, []);

  const libraryBusy = library.some((i) => i.status === 'queued' || i.status === 'downloading');
  useEffect(() => {
    void refreshLibrary();
    const timer = window.setInterval(() => void refreshLibrary(), libraryBusy ? 1500 : 6000);
    return () => window.clearInterval(timer);
  }, [refreshLibrary, libraryBusy]);

  const handleRenderFinal = async (jobId: string) => {
    setRenderingFinal(jobId);
    setRunError(null);
    try {
      upsertJob(await api.renderFinal(jobId));
    } catch (err) {
      setRunError(err instanceof Error ? err.message : '1080p render failed');
    } finally {
      setRenderingFinal(null);
    }
  };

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
    const matched =
      visibleSkills.find((s) => s.slash_command.toLowerCase() === slash.toLowerCase()) ??
      visibleSkills.find((s) => s.id.toLowerCase().includes(slash.slice(1).toLowerCase()));
    if (matched) setSelectedSkill(matched);
    setMessage(template);
  };

  const registerReference = async (req: { url?: string; path?: string }) => {
    setReferenceRegistering(true);
    setReferenceError(null);
    try {
      setReference(await api.createReference(req));
    } catch (err) {
      setReferenceError(err instanceof Error ? err.message : 'Could not add the reference');
    } finally {
      setReferenceRegistering(false);
    }
  };

  const handleAttachReferenceUrl = (url: string) => {
    void registerReference({ url });
  };

  const handleAttachReferenceFile = async (file: File) => {
    setReferenceRegistering(true);
    setReferenceError(null);
    try {
      const [probe] = await api.uploadFiles([file]);
      if (!probe) throw new Error('The upload returned no file');
      setReference(await api.createReference({ path: probe.path }));
    } catch (err) {
      setReferenceError(err instanceof Error ? err.message : 'Could not add the reference');
    } finally {
      setReferenceRegistering(false);
    }
  };

  const handleRemoveReference = () => {
    const id = reference?.id;
    setReference(null);
    setReferenceError(null);
    if (id) void api.deleteReference(id).catch(() => undefined);
  };

  const handleNewThread = () => {
    setReference(null);
    setReferenceError(null);
    setActiveThread(null);
    setActiveJob(null);
    setSelectedItem(null);
    setPlayheadSec(0);
    setRunError(null);
  };

  const handleSelectThread = (th: DirectorThread) => {
    setActiveThread(th);
    setReferenceError(null);
    if (th.reference_id) {
      if (reference?.id !== th.reference_id) {
        api
          .getReference(th.reference_id)
          .then(setReference)
          .catch(() => setReference(null));
      }
    } else {
      setReference(null);
    }
    if (th.selected_style) setSelectedStyle(th.selected_style);
    if (th.music_url) setMusicUrl(th.music_url);
    if (th.duration_sec) setDurationSec(th.duration_sec);
    if (th.captions_text) setCaptionsText(th.captions_text);
    const matchingJob = th.active_job_id
      ? jobs.find((j) => j.id === th.active_job_id) ?? null
      : null;
    setActiveJob(matchingJob);
    setSelectedItem(null);
    setPlayheadSec(0);
    setRunError(null);
  };

  const handleSubmitJob = async (submitOpts?: {
    autoBuild?: boolean;
    overrideText?: string;
    answers?: Record<string, string[]>;
  }) => {
    const rawText = submitOpts?.overrideText ?? message;
    const trimmed = rawText.trim();
    if (
      !trimmed &&
      !selectedSkill &&
      !selectedStyle &&
      attachedFiles.length === 0 &&
      !submitOpts?.answers
    ) {
      return;
    }

    if (referenceRegistering || (reference && reference.status !== 'ready' && reference.status !== 'failed')) {
      setRunError('The reference is still being analyzed. Send again when its card shows the shot preview.');
      return;
    }
    if (reference?.status === 'failed') {
      setRunError('The reference could not be analyzed. Remove it or add a different one.');
      return;
    }
    if (selectedSkill?.builtin_pipeline === 'reference-edit' && !reference) {
      setRunError('Add a reference video above before running /reference-edit.');
      return;
    }

    setSubmitting(true);
    setRunError(null);
    setSelectedItem(null);
    setPlayheadSec(0);

    const mediaUrls = extractMediaUrls(trimmed);
    const localFiles = attachedFiles.map((f) => f.path);

    // If a non-universal legacy skill is explicitly selected (e.g. /smart-clean, /auto-captions, /reel-recreate),
    // dispatch directly to the legacy skill runner.
    const isUniversalOrChat =
      !selectedSkill ||
      selectedSkill.builtin_pipeline === 'edit' ||
      selectedSkill.builtin_pipeline === 'reference-edit' ||
      (selectedSkill.builtin_pipeline?.startsWith('edit:') ?? false);

    if (!isUniversalOrChat && selectedSkill) {
      const finalMessage = trimmed || `Run ${selectedSkill.slash_command}`;
      const options: Record<string, unknown> = {};
      if (selectedStyle) options.style = selectedStyle;
      if (musicUrl.trim()) options.music_url = musicUrl.trim();
      if (durationSec) options.duration_sec = durationSec;
      if (captionsText.trim()) options.captions = captionsText.trim();
      if (reference?.status === 'ready') options.reference_id = reference.id;
      try {
        const created = await api.runJob({
          message: finalMessage,
          skill_id: selectedSkill.id,
          model: config?.active_model_id ?? null,
          media_urls: mediaUrls,
          local_files: localFiles,
          options,
        });
        setActiveJob(created);
        setJobs((prev) => [created, ...prev.filter((j) => j.id !== created.id)]);
        if (!submitOpts?.overrideText) setMessage('');
      } catch (err) {
        setRunError(err instanceof Error ? err.message : 'Failed to start job');
      } finally {
        setSubmitting(false);
      }
      return;
    }

    // Conversational T3-Code-style Director thread
    const skillStyle = selectedSkill?.builtin_pipeline?.startsWith('edit:')
      ? selectedSkill.builtin_pipeline.slice(5)
      : null;
    const effectiveStyle = selectedStyle ?? skillStyle;

    try {
      let threadId = activeThread?.id;
      if (!threadId) {
        const createdThread = await api.createThread();
        threadId = createdThread.id;
      }

      const res = await api.postThreadMessage(threadId, {
        text: trimmed,
        local_files: localFiles,
        media_urls: mediaUrls,
        style_id: effectiveStyle,
        music_url: musicUrl.trim() || null,
        duration_sec: durationSec,
        captions_text: captionsText.trim() || null,
        answers: submitOpts?.answers ?? null,
        auto_build: Boolean(submitOpts?.autoBuild),
        reference_id: reference?.id ?? '',
        model: config?.active_model_id ?? null,
      });

      setActiveThread(res.thread);
      setThreads((prev) => [res.thread, ...prev.filter((t) => t.id !== res.thread.id)]);
      if (res.thread.selected_style) setSelectedStyle(res.thread.selected_style);

      if (res.job) {
        setActiveJob(res.job);
        setJobs((prev) => [res.job!, ...prev.filter((j) => j.id !== res.job!.id)]);
      }
      if (!submitOpts?.overrideText && !submitOpts?.answers) {
        setMessage('');
      }
    } catch (err) {
      setRunError(err instanceof Error ? err.message : 'Director turn failed');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="h-screen w-screen overflow-hidden flex flex-col bg-[#0f1012] text-[#ecebe7]">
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
          skills={visibleSkills}
          jobs={jobs}
          threads={threads}
          activeThreadId={activeThread?.id ?? null}
          attachedFiles={attachedFiles}
          activeJobId={activeJob?.id ?? null}
          selectedSkillId={selectedSkill?.id ?? null}
          reloadingSkills={reloadingSkills}
          onSelectSkill={(s) => setSelectedSkill(s)}
          onSelectJob={(job) => {
            setActiveJob(job);
            const matchedThread = threads.find((t) => t.active_job_id === job.id) ?? null;
            setActiveThread(matchedThread);
            setSelectedItem(null);
            setPlayheadSec(0);
            setRunError(null);
          }}
          onSelectThread={handleSelectThread}
          onNewSequence={handleNewThread}
          onOpenLinkSkill={() => setLinkSkillOpen(true)}
          onReloadSkills={handleReloadSkills}
          onTriggerUpload={() => fileInputRef.current?.click()}
          onRemoveFile={(path) =>
            setAttachedFiles((prev) => prev.filter((f) => f.path !== path))
          }
          libraryItems={library}
          onAttachProbe={(probe) =>
            setAttachedFiles((prev) =>
              prev.some((f) => f.path === probe.path) ? prev : [...prev, probe]
            )
          }
          onLibraryChanged={() => void refreshLibrary()}
          onOpenMovieBox={() => setMovieboxOpen(true)}
        />

        <ProgramMonitor
          activeJob={activeJob}
          playheadSec={playheadSec}
          onSeek={setPlayheadSec}
          onQuickStart={handleQuickStart}
          onTriggerUpload={() => fileInputRef.current?.click()}
          onOpenMovieBox={() => setMovieboxOpen(true)}
          styles={styles}
          selectedStyle={selectedStyle}
          onSelectStyle={setSelectedStyle}
          attachedCount={attachedFiles.length}
          renderingFinal={renderingFinal === activeJob?.id}
          onRenderFinal={handleRenderFinal}
          onNewEdit={handleNewThread}
          musicUrl={musicUrl}
          durationSec={durationSec}
          captionsText={captionsText}
          latestBlueprint={activeThread?.latest_blueprint ?? null}
        />

        <DirectorPanel
          skills={skills}
          activeJob={activeJob}
          activeThread={activeThread}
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
          onNewThread={handleNewThread}
          styles={styles}
          selectedStyle={selectedStyle}
          onSelectStyle={setSelectedStyle}
          musicUrl={musicUrl}
          onMusicUrlChange={setMusicUrl}
          durationSec={durationSec}
          onDurationChange={setDurationSec}
          captionsText={captionsText}
          onCaptionsChange={setCaptionsText}
          renderingFinal={renderingFinal === activeJob?.id}
          onRenderFinal={handleRenderFinal}
          reference={reference}
          referenceRegistering={referenceRegistering}
          referenceError={referenceError}
          onAttachReferenceUrl={handleAttachReferenceUrl}
          onAttachReferenceFile={(file) => void handleAttachReferenceFile(file)}
          onRemoveReference={handleRemoveReference}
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

      <MovieBoxBrowser
        open={movieboxOpen}
        onClose={() => setMovieboxOpen(false)}
        onAdded={() => void refreshLibrary()}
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
