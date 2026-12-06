import { useEffect, useState } from 'react';
import { Folder, KeyRound, Plus, Save, Server, Trash2, X } from 'lucide-react';
import type { AppConfig } from '../types';

interface SettingsModalProps {
  open: boolean;
  config: AppConfig | null;
  onClose: () => void;
  onSave: (updated: AppConfig) => Promise<void>;
}

export function SettingsModal({ open, config, onClose, onSave }: SettingsModalProps) {
  const [draft, setDraft] = useState<AppConfig | null>(config);
  const [newSkillDir, setNewSkillDir] = useState('');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open && config) {
      setDraft(structuredClone(config));
      setError(null);
      setNewSkillDir('');
    }
  }, [open, config]);

  if (!open || !draft) return null;

  const activeIdx = Math.max(
    0,
    draft.models.findIndex((m) => m.id === draft.active_model_id)
  );
  const activeModel = draft.models[activeIdx];

  const updateActiveModelField = (field: 'base_url' | 'model_name', value: string) => {
    const nextModels = draft.models.map((m, idx) =>
      idx === activeIdx ? { ...m, [field]: value } : m
    );
    setDraft({ ...draft, models: nextModels });
  };

  const addExtraDir = () => {
    const trimmed = newSkillDir.trim();
    if (!trimmed) return;
    if (!draft.extra_skill_dirs.includes(trimmed)) {
      setDraft({
        ...draft,
        extra_skill_dirs: [...draft.extra_skill_dirs, trimmed],
      });
    }
    setNewSkillDir('');
  };

  const removeExtraDir = (dir: string) => {
    setDraft({
      ...draft,
      extra_skill_dirs: draft.extra_skill_dirs.filter((d) => d !== dir),
    });
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onSave(draft);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save configuration');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4">
      <div className="w-full max-w-xl rounded-2xl bg-[#131620] border border-[#272d40] shadow-2xl overflow-hidden flex flex-col max-h-[88vh]">
        <div className="px-5 py-4 border-b border-[#222738] flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">Engine & Model Settings</h2>
            <p className="text-xs text-zinc-400 mt-0.5">
              Configure LLM endpoint, API key, Whisper transcription, and skill folders.
            </p>
          </div>
          <button
            onClick={onClose}
            className="p-1.5 rounded-lg hover:bg-[#1e2333] text-zinc-400 hover:text-zinc-200 cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="p-5 space-y-5 overflow-y-auto">
          {error && (
            <div className="rounded-lg bg-rose-500/10 border border-rose-500/30 px-3 py-2 text-xs text-rose-300">
              {error}
            </div>
          )}

          {/* Active Model LLM Settings */}
          {activeModel && (
            <div className="space-y-3">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-zinc-300">
                <Server className="w-3.5 h-3.5 text-indigo-400" />
                <span>Active Model: {activeModel.label}</span>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div>
                  <label className="block text-[11px] text-zinc-400 mb-1">
                    LLM Base URL
                  </label>
                  <input
                    type="text"
                    value={activeModel.base_url}
                    onChange={(e) => updateActiveModelField('base_url', e.target.value)}
                    placeholder="http://127.0.0.1:11434/v1"
                    className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
                  />
                </div>
                <div>
                  <label className="block text-[11px] text-zinc-400 mb-1">
                    Model Identifier
                  </label>
                  <input
                    type="text"
                    value={activeModel.model_name}
                    onChange={(e) => updateActiveModelField('model_name', e.target.value)}
                    placeholder="qwen4:35b-a3b"
                    className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
                  />
                </div>
              </div>

              <div>
                <label className="flex items-center gap-1.5 text-[11px] text-zinc-400 mb-1">
                  <KeyRound className="w-3 h-3" />
                  <span>LLM API Key (optional for local Ollama / LM Studio)</span>
                </label>
                <input
                  type="password"
                  value={draft.api_key}
                  onChange={(e) => setDraft({ ...draft, api_key: e.target.value })}
                  placeholder="sk-..."
                  className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
                />
              </div>
            </div>
          )}

          {/* Whisper Settings */}
          <div className="space-y-3 pt-2 border-t border-[#1f2433]">
            <div className="text-xs font-semibold text-zinc-300">
              Whisper Transcription Endpoint
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div>
                <label className="block text-[11px] text-zinc-400 mb-1">
                  Whisper Base URL
                </label>
                <input
                  type="text"
                  value={draft.whisper_base_url}
                  onChange={(e) =>
                    setDraft({ ...draft, whisper_base_url: e.target.value })
                  }
                  placeholder="https://api.openai.com/v1 or local server"
                  className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
                />
              </div>
              <div>
                <label className="block text-[11px] text-zinc-400 mb-1">
                  Whisper Model
                </label>
                <input
                  type="text"
                  value={draft.whisper_model}
                  onChange={(e) =>
                    setDraft({ ...draft, whisper_model: e.target.value })
                  }
                  placeholder="whisper-1"
                  className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
                />
              </div>
            </div>
            <div>
              <label className="block text-[11px] text-zinc-400 mb-1">
                Whisper API Key
              </label>
              <input
                type="password"
                value={draft.whisper_api_key}
                onChange={(e) =>
                  setDraft({ ...draft, whisper_api_key: e.target.value })
                }
                placeholder="Optional Whisper API key"
                className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
              />
            </div>
          </div>

          {/* Extra Skill Directories */}
          <div className="space-y-2.5 pt-2 border-t border-[#1f2433]">
            <div className="flex items-center gap-1.5 text-xs font-semibold text-zinc-300">
              <Folder className="w-3.5 h-3.5 text-indigo-400" />
              <span>Extra Skill Directories</span>
            </div>
            <div className="flex gap-2">
              <input
                type="text"
                value={newSkillDir}
                onChange={(e) => setNewSkillDir(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    addExtraDir();
                  }
                }}
                placeholder="C:\Users\...\craftee-films-skills"
                className="flex-1 rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2 text-xs font-mono text-zinc-200 focus:outline-none focus:border-indigo-500"
              />
              <button
                type="button"
                onClick={addExtraDir}
                className="px-3 py-2 rounded-lg bg-[#1c2130] hover:bg-[#252b3e] border border-[#2f3750] text-xs font-medium text-zinc-200 flex items-center gap-1 cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5" />
                Add
              </button>
            </div>
            {draft.extra_skill_dirs.length === 0 ? (
              <p className="text-[11px] text-zinc-500 italic">
                No extra skill folders configured.
              </p>
            ) : (
              <div className="space-y-1.5">
                {draft.extra_skill_dirs.map((dir) => (
                  <div
                    key={dir}
                    className="flex items-center justify-between gap-2 px-3 py-1.5 rounded-lg bg-[#0c0e14] border border-[#202534]"
                  >
                    <span className="text-[11px] font-mono text-zinc-300 truncate">
                      {dir}
                    </span>
                    <button
                      type="button"
                      onClick={() => removeExtraDir(dir)}
                      className="p-1 text-zinc-500 hover:text-rose-400 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div className="flex items-center justify-end gap-2 pt-3 border-t border-[#1f2433]">
            <button
              type="button"
              onClick={onClose}
              className="px-3.5 py-2 rounded-lg bg-[#191d29] hover:bg-[#232838] text-xs font-medium text-zinc-300 cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving}
              className="px-4 py-2 rounded-lg bg-indigo-600 hover:bg-indigo-500 text-xs font-medium text-white flex items-center gap-1.5 cursor-pointer disabled:opacity-60"
            >
              <Save className="w-3.5 h-3.5" />
              <span>{saving ? 'Saving...' : 'Save Settings'}</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
