import type {
  AppConfig,
  BridgeStatus,
  ChatRunRequest,
  JobState,
  SendToPremiereResponse,
  SkillManifest,
  UploadResponse,
} from './types';

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, init);
  if (!res.ok) {
    const text = await res.text().catch(() => '');
    throw new Error(text || `Request failed (${res.status})`);
  }
  return res.json() as Promise<T>;
}

export const api = {
  getConfig(): Promise<AppConfig> {
    return requestJson<AppConfig>('/api/config');
  },

  updateConfig(config: AppConfig): Promise<AppConfig> {
    return requestJson<AppConfig>('/api/config', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(config),
    });
  },

  listSkills(): Promise<SkillManifest[]> {
    return requestJson<SkillManifest[]>('/api/skills');
  },

  reloadSkills(): Promise<SkillManifest[]> {
    return requestJson<SkillManifest[]>('/api/skills/reload', {
      method: 'POST',
    });
  },

  addSkillPath(path: string): Promise<SkillManifest[]> {
    return requestJson<SkillManifest[]>('/api/skills/add-path', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path }),
    });
  },

  uploadMedia(files: FileList | File[]): Promise<UploadResponse> {
    const form = new FormData();
    Array.from(files).forEach((file) => {
      form.append('file', file, file.name);
    });
    return requestJson<UploadResponse>('/api/uploads', {
      method: 'POST',
      body: form,
    });
  },

  listJobs(): Promise<JobState[]> {
    return requestJson<JobState[]>('/api/jobs');
  },

  getJob(id: string): Promise<JobState> {
    return requestJson<JobState>(`/api/jobs/${encodeURIComponent(id)}`);
  },

  runJob(payload: ChatRunRequest): Promise<JobState> {
    return requestJson<JobState>('/api/jobs/run', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
  },

  sendToPremiere(jobId: string): Promise<SendToPremiereResponse> {
    return requestJson<SendToPremiereResponse>(
      `/api/jobs/${encodeURIComponent(jobId)}/send-to-premiere`,
      { method: 'POST' }
    );
  },

  getPremiereStatus(): Promise<BridgeStatus> {
    return requestJson<BridgeStatus>('/api/premiere/status');
  },

  downloadUrl(
    jobId: string,
    kind:
      | 'premiere_xml'
      | 'otio_json'
      | 'extendscript_jsx'
      | 'captions_srt'
      | 'timeline_json'
      | 'preview_video'
  ): string {
    return `/api/jobs/${encodeURIComponent(jobId)}/download/${kind}`;
  },

  jobWsUrl(jobId: string): string {
    const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    return `${proto}//${window.location.host}/ws/jobs/${encodeURIComponent(jobId)}`;
  },
};

export function formatTimecode(sec: number, fps = 30): string {
  const safe = Math.max(0, Number.isFinite(sec) ? sec : 0);
  const mins = Math.floor(safe / 60);
  const remSec = Math.floor(safe % 60);
  const frames = Math.floor((safe - Math.floor(safe)) * fps);
  const mm = String(mins).padStart(2, '0');
  const ss = String(remSec).padStart(2, '0');
  const ff = String(frames).padStart(2, '0');
  return `${mm}:${ss}:${ff}`;
}

export function formatSeconds(sec: number): string {
  const safe = Math.max(0, Number.isFinite(sec) ? sec : 0);
  if (safe < 60) {
    return `${safe.toFixed(1)}s`;
  }
  const mins = Math.floor(safe / 60);
  const rem = (safe % 60).toFixed(1).padStart(4, '0');
  return `${mins}m ${rem}s`;
}

export function extractMediaUrls(text: string): string[] {
  const regex = /https?:\/\/[^\s"'<>]+/gi;
  const matches = text.match(regex) ?? [];
  return Array.from(
    new Set(
      matches.map((u) => u.replace(/[),.;!?]+$/, ''))
    )
  );
}
