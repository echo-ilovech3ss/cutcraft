import type {
  AppConfig,
  BridgeStatus,
  ChatRunRequest,
  ConnectionTestResult,
  CreateReferenceRequest,
  JobState,
  ModelPreset,
  ProviderKind,
  ReferenceRecord,
  SendToPremiereResponse,
  SkillManifest,
  EditStyle,
  LibraryItem,
  MbShelf,
  MbStreams,
  MbTitle,
  MbTitleDetails,
  MbUseRequest,
  DirectorThread,
  ThreadMessageRequest,
  ThreadTurnResponse,
  UsageBudget,
  UsageSnapshot,
  VideoProbe,
} from './types';

async function jsonFetch<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    ...init,
    headers: {
      ...(init?.body instanceof FormData ? {} : { 'Content-Type': 'application/json' }),
      ...(init?.headers ?? {}),
    },
  });
  if (!res.ok) {
    const text = await res.text().catch(() => '');
    throw new Error(text || `Request failed (${res.status})`);
  }
  return (await res.json()) as T;
}

export const api = {
  getConfig: () => jsonFetch<AppConfig>('/api/config'),
  updateConfig: (cfg: AppConfig) =>
    jsonFetch<AppConfig>('/api/config', {
      method: 'POST',
      body: JSON.stringify(cfg),
    }),

  getUsage: () => jsonFetch<UsageSnapshot>('/api/usage'),
  setUsageBudget: (budget: UsageBudget) =>
    jsonFetch<UsageSnapshot>('/api/usage/budget', {
      method: 'POST',
      body: JSON.stringify(budget),
    }),
  resetUsage: () => jsonFetch<UsageSnapshot>('/api/usage/reset', { method: 'POST' }),

  testModel: (preset: ModelPreset, fallbackApiKey: string) =>
    jsonFetch<ConnectionTestResult>('/api/models/test', {
      method: 'POST',
      body: JSON.stringify({ preset, fallback_api_key: fallbackApiKey }),
    }),

  discoverModels: (providerKind: ProviderKind, baseUrl: string, apiKey: string) =>
    jsonFetch<{ models: string[] }>('/api/models/discover', {
      method: 'POST',
      body: JSON.stringify({
        provider_kind: providerKind,
        base_url: baseUrl,
        api_key: apiKey,
      }),
    }),

  listSkills: () => jsonFetch<SkillManifest[]>('/api/skills'),
  reloadSkills: () => jsonFetch<SkillManifest[]>('/api/skills/reload', { method: 'POST' }),
  addSkillPath: (path: string) =>
    jsonFetch<SkillManifest[]>('/api/skills/add-path', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),

  uploadFiles: async (files: File[]): Promise<VideoProbe[]> => {
    const form = new FormData();
    for (const file of files) {
      form.append('file', file, file.name);
    }
    const res = await jsonFetch<{ files: VideoProbe[] }>('/api/uploads', {
      method: 'POST',
      body: form,
    });
    return res.files ?? [];
  },

  listReferences: () => jsonFetch<ReferenceRecord[]>('/api/references'),
  getReference: (id: string) =>
    jsonFetch<ReferenceRecord>(`/api/references/${encodeURIComponent(id)}`),
  createReference: (req: CreateReferenceRequest) =>
    jsonFetch<ReferenceRecord>('/api/references', {
      method: 'POST',
      body: JSON.stringify(req),
    }),
  deleteReference: async (id: string): Promise<void> => {
    const res = await fetch(`/api/references/${encodeURIComponent(id)}`, { method: 'DELETE' });
    if (!res.ok && res.status !== 404) {
      throw new Error((await res.text().catch(() => '')) || `Request failed (${res.status})`);
    }
  },
  referenceStripUrl: (id: string) => `/api/references/${encodeURIComponent(id)}/strip`,

  listJobs: () => jsonFetch<JobState[]>('/api/jobs'),
  getJob: (id: string) => jsonFetch<JobState>(`/api/jobs/${encodeURIComponent(id)}`),
  runJob: (req: ChatRunRequest) =>
    jsonFetch<JobState>('/api/jobs/run', {
      method: 'POST',
      body: JSON.stringify(req),
    }),

  sendToPremiere: (jobId: string) =>
    jsonFetch<SendToPremiereResponse>(
      `/api/jobs/${encodeURIComponent(jobId)}/send-to-premiere`,
      { method: 'POST' }
    ),

  getPremiereStatus: () => jsonFetch<BridgeStatus>('/api/premiere/status'),

  listStyles: () => jsonFetch<EditStyle[]>('/api/styles'),
  listLibrary: () => jsonFetch<LibraryItem[]>('/api/library'),
  deleteLibraryItem: async (id: string) => {
    await fetch(`/api/library/${encodeURIComponent(id)}`, { method: 'DELETE' });
  },
  libraryThumbUrl: (id: string) => `/api/library/${encodeURIComponent(id)}/thumb`,
  ingestUrl: (url: string, title?: string) =>
    jsonFetch<LibraryItem>('/api/ingest/stream', {
      method: 'POST',
      body: JSON.stringify({ url, title, source: 'cutcraft-ui' }),
    }),
  mbHome: () => jsonFetch<MbShelf[]>('/api/moviebox/home'),
  mbSearch: (q: string) => jsonFetch<MbTitle[]>(`/api/moviebox/search?q=${encodeURIComponent(q)}`),
  mbTitle: (id: string) => jsonFetch<MbTitleDetails>(`/api/moviebox/title/${encodeURIComponent(id)}`),
  mbStreams: (id: string, season: number, episode: number) =>
    jsonFetch<MbStreams>(
      `/api/moviebox/streams?id=${encodeURIComponent(id)}&season=${season}&episode=${episode}`
    ),
  mbUse: (req: MbUseRequest) =>
    jsonFetch<LibraryItem>('/api/moviebox/use', { method: 'POST', body: JSON.stringify(req) }),
  renderFinal: (jobId: string) =>
    jsonFetch<JobState>(`/api/jobs/${encodeURIComponent(jobId)}/render-final`, { method: 'POST' }),

  listThreads: () => jsonFetch<DirectorThread[]>('/api/threads'),
  createThread: (title?: string) =>
    jsonFetch<DirectorThread>('/api/threads', {
      method: 'POST',
      body: JSON.stringify({ title }),
    }),
  getThread: (id: string) => jsonFetch<DirectorThread>(`/api/threads/${encodeURIComponent(id)}`),
  deleteThread: async (id: string) => {
    await fetch(`/api/threads/${encodeURIComponent(id)}`, { method: 'DELETE' });
  },
  postThreadMessage: (threadId: string, req: ThreadMessageRequest) =>
    jsonFetch<ThreadTurnResponse>(`/api/threads/${encodeURIComponent(threadId)}/message`, {
      method: 'POST',
      body: JSON.stringify(req),
    }),

  downloadUrl: (jobId: string, kind: string) =>
    `/api/jobs/${encodeURIComponent(jobId)}/download/${encodeURIComponent(kind)}`,

  jobWsUrl: (jobId: string) => {
    const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    return `${proto}//${window.location.host}/ws/jobs/${encodeURIComponent(jobId)}`;
  },
};

export function extractMediaUrls(text: string): string[] {
  const matches = text.match(/https?:\/\/[^\s"'<>]+/gi) ?? [];
  return Array.from(new Set(matches.map((u) => u.replace(/[),.;]+$/, ''))));
}

export function formatTimecode(sec: number, fps = 30): string {
  const safe = Math.max(0, sec);
  const totalFrames = Math.round(safe * fps);
  const f = totalFrames % Math.round(fps);
  const totalSec = Math.floor(safe);
  const s = totalSec % 60;
  const m = Math.floor(totalSec / 60) % 60;
  const h = Math.floor(totalSec / 3600);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(h)}:${pad(m)}:${pad(s)}:${pad(f)}`;
}
