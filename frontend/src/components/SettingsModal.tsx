import { useEffect, useState } from 'react';
import {
  X,
  Plus,
  Trash2,
  CheckCircle2,
  AlertCircle,
  Loader2,
  RefreshCw,
  Zap,
  Eye,
  EyeOff,
} from 'lucide-react';
import { api } from '../api';
import type {
  AppConfig,
  ConnectionTestResult,
  IntelligenceMode,
  ModelPreset,
  ProviderKind,
} from '../types';

interface SettingsModalProps {
  open: boolean;
  config: AppConfig | null;
  onClose: () => void;
  onSave: (cfg: AppConfig) => Promise<void>;
}

export function SettingsModal({ open, config, onClose, onSave }: SettingsModalProps) {
  const [draft, setDraft] = useState<AppConfig | null>(null);
  const [selectedId, setSelectedId] = useState<string>('');
  const [section, setSection] = useState<'models' | 'audio_skills'>('models');
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);

  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<ConnectionTestResult | null>(null);

  const [discovering, setDiscovering] = useState(false);
  const [discoveredModels, setDiscoveredModels] = useState<string[]>([]);
  const [discoverError, setDiscoverError] = useState<string | null>(null);

  useEffect(() => {
    if (open && config) {
      const cloned: AppConfig = JSON.parse(JSON.stringify(config));
      setDraft(cloned);
      setSelectedId(cloned.active_model_id || cloned.models[0]?.id || '');
      setTestResult(null);
      setDiscoveredModels([]);
      setDiscoverError(null);
    }
  }, [open, config]);

  if (!open || !draft) return null;

  const selectedModel =
    draft.models.find((m) => m.id === selectedId) ?? draft.models[0] ?? null;

  const updateSelectedModel = (patch: Partial<ModelPreset>) => {
    if (!selectedModel) return;
    setDraft({
      ...draft,
      models: draft.models.map((m) =>
        m.id === selectedModel.id ? { ...m, ...patch } : m
      ),
    });
    setTestResult(null);
  };

  const handleAddCustomModel = () => {
    const id = `custom-${Date.now().toString(36)}`;
    const created: ModelPreset = {
      id,
      label: 'Custom API Model',
      provider: 'Custom Endpoint',
      provider_kind: 'openai_compatible',
      base_url: 'https://api.openai.com/v1',
      model_name: 'gpt-4.1',
      api_key: '',
      reasoning_effort: 'high',
      intelligence_mode: 'director',
      supports_vision: true,
      supports_tools: true,
      note: 'Custom endpoint in Director mode',
    };
    setDraft({
      ...draft,
      active_model_id: id,
      models: [created, ...draft.models],
    });
    setSelectedId(id);
    setTestResult(null);
    setDiscoveredModels([]);
  };

  const handleDeleteModel = (id: string) => {
    if (draft.models.length <= 1) return;
    const remaining = draft.models.filter((m) => m.id !== id);
    const nextActive =
      draft.active_model_id === id ? remaining[0].id : draft.active_model_id;
    setDraft({
      ...draft,
      active_model_id: nextActive,
      models: remaining,
    });
    setSelectedId(remaining[0].id);
  };

  const handleTest = async () => {
    if (!selectedModel) return;
    setTesting(true);
    setTestResult(null);
    try {
      const res = await api.testModel(selectedModel, draft.api_key);
      setTestResult(res);
    } catch (err) {
      setTestResult({
        ok: false,
        latency_ms: 0,
        error: err instanceof Error ? err.message : 'Connection failed',
      });
    } finally {
      setTesting(false);
    }
  };

  const handleDiscover = async () => {
    if (!selectedModel) return;
    setDiscovering(true);
    setDiscoverError(null);
    try {
      const key = selectedModel.api_key.trim() || draft.api_key.trim();
      const res = await api.discoverModels(
        selectedModel.provider_kind,
        selectedModel.base_url,
        key
      );
      setDiscoveredModels(res.models);
      if (res.models.length === 0) {
        setDiscoverError('Endpoint returned 0 models.');
      }
    } catch (err) {
      setDiscoverError(err instanceof Error ? err.message : 'Failed to fetch models');
    } finally {
      setDiscovering(false);
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSave(draft);
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/70 flex items-center justify-center p-4">
      <div className="w-full max-w-4xl h-[600px] max-h-[90vh] bg-[#181A1D] border border-[#32363D] rounded-[4px] flex flex-col overflow-hidden shadow-2xl">
        {/* Header */}
        <div className="h-11 shrink-0 px-4 border-b border-[#2B2E33] flex items-center justify-between">
          <div className="flex items-center gap-4">
            <span className="text-sm font-semibold text-[#E8E6E1]">
              Models, endpoints & skills
            </span>
            <div className="flex items-center gap-1">
              <button
                onClick={() => setSection('models')}
                className={`h-7 px-2.5 rounded-[2px] text-xs cursor-pointer ${
                  section === 'models'
                    ? 'bg-[#25282E] text-[#E8E6E1]'
                    : 'text-[#93979F] hover:text-[#E8E6E1]'
                }`}
              >
                AI Models & APIs
              </button>
              <button
                onClick={() => setSection('audio_skills')}
                className={`h-7 px-2.5 rounded-[2px] text-xs cursor-pointer ${
                  section === 'audio_skills'
                    ? 'bg-[#25282E] text-[#E8E6E1]'
                    : 'text-[#93979F] hover:text-[#E8E6E1]'
                }`}
              >
                Whisper & Skill folders
              </button>
            </div>
          </div>

          <button
            onClick={onClose}
            className="p-1 text-[#93979F] hover:text-[#E8E6E1] cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Body */}
        {section === 'models' ? (
          <div className="flex-1 min-h-0 flex overflow-hidden">
            {/* Left Model List */}
            <div className="w-64 shrink-0 border-r border-[#2B2E33] flex flex-col bg-[#141517]">
              <div className="p-2.5 border-b border-[#2B2E33]">
                <button
                  onClick={handleAddCustomModel}
                  className="w-full h-8 px-2.5 rounded-[3px] bg-[#E5A00D] hover:bg-[#F0AE24] text-[#141517] font-medium text-xs flex items-center justify-center gap-1.5 cursor-pointer"
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>Add custom endpoint</span>
                </button>
              </div>
              <div className="flex-1 overflow-y-auto p-2 space-y-1">
                {draft.models.map((m) => {
                  const isSel = selectedModel?.id === m.id;
                  const isActive = draft.active_model_id === m.id;
                  return (
                    <button
                      key={m.id}
                      onClick={() => {
                        setSelectedId(m.id);
                        setTestResult(null);
                        setDiscoveredModels([]);
                        setDiscoverError(null);
                      }}
                      className={`w-full text-left px-2.5 py-2 rounded-[3px] border cursor-pointer transition-colors ${
                        isSel
                          ? 'bg-[#22252A] border-[#3A3E45] text-[#E8E6E1]'
                          : 'border-transparent hover:bg-[#1C1E21] text-[#93979F]'
                      }`}
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-xs font-medium truncate">{m.label}</span>
                        {isActive && (
                          <span className="w-1.5 h-1.5 rounded-full bg-[#E5A00D] shrink-0" />
                        )}
                      </div>
                      <span className="block font-mono text-[10px] text-[#666B73] truncate mt-0.5">
                        {m.model_name}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Right Endpoint Configurator */}
            {selectedModel && (
              <div className="flex-1 overflow-y-auto p-4 space-y-4 text-xs">
                <div className="flex items-center justify-between gap-2 pb-3 border-b border-[#2B2E33]">
                  <div>
                    <h3 className="text-sm font-medium text-[#E8E6E1]">
                      {selectedModel.label}
                    </h3>
                    <p className="text-[11px] text-[#93979F]">
                      Supports OpenAI-compatible APIs, Anthropic Messages, Google Gemini, OpenRouter, Groq, DeepSeek, Ollama, LM Studio, or any custom proxy.
                    </p>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      onClick={() =>
                        setDraft({ ...draft, active_model_id: selectedModel.id })
                      }
                      disabled={draft.active_model_id === selectedModel.id}
                      className="h-7 px-2.5 rounded-[2px] bg-[#22252A] hover:bg-[#2D3138] disabled:opacity-40 border border-[#32363D] text-[#E8E6E1] cursor-pointer"
                    >
                      {draft.active_model_id === selectedModel.id
                        ? 'Active model'
                        : 'Set active'}
                    </button>
                    {draft.models.length > 1 && (
                      <button
                        onClick={() => handleDeleteModel(selectedModel.id)}
                        title="Delete preset"
                        className="h-7 w-7 rounded-[2px] hover:bg-[#E06C75]/20 text-[#93979F] hover:text-[#E06C75] flex items-center justify-center cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    )}
                  </div>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <label className="space-y-1">
                    <span className="text-[#93979F]">Display name</span>
                    <input
                      value={selectedModel.label}
                      onChange={(e) => updateSelectedModel({ label: e.target.value })}
                      className="w-full h-8 px-2.5 bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                    />
                  </label>

                  <label className="space-y-1">
                    <span className="text-[#93979F]">API / CLI protocol</span>
                    <select
                      value={selectedModel.provider_kind}
                      onChange={(e) =>
                        updateSelectedModel({
                          provider_kind: e.target.value as ProviderKind,
                        })
                      }
                      className="w-full h-8 px-2 bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                    >
                      <option value="agy_cli">Antigravity CLI (agy -p)</option>
                      <option value="claude_cli">Claude Code CLI (claude -p)</option>
                      <option value="gemini_cli">Gemini CLI (gemini -p)</option>
                      <option value="opencode_cli">
                        OpenCode CLI (opencode run, any provider you set up in OpenCode)
                      </option>
                      <option value="openai_compatible">
                        OpenAI-compatible HTTP (OpenAI, OpenRouter, DeepSeek, Local, Proxy)
                      </option>
                      <option value="anthropic">Anthropic native HTTP (/v1/messages)</option>
                      <option value="gemini">Google Gemini native HTTP (generateContent)</option>
                      <option value="deterministic">Deterministic Rust (No LLM)</option>
                    </select>
                  </label>
                </div>

                {selectedModel.provider_kind !== 'deterministic' && (
                  <>
                    {!['agy_cli', 'claude_cli', 'gemini_cli', 'opencode_cli'].includes(
                      selectedModel.provider_kind
                    ) ? (
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                        <label className="space-y-1">
                          <span className="text-[#93979F]">Base URL</span>
                          <input
                            value={selectedModel.base_url}
                            onChange={(e) =>
                              updateSelectedModel({ base_url: e.target.value })
                            }
                            placeholder="https://openrouter.ai/api/v1"
                            className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                          />
                        </label>

                        <label className="space-y-1">
                          <span className="text-[#93979F]">API key (stored locally)</span>
                          <div className="relative">
                            <input
                              type={showKey ? 'text' : 'password'}
                              value={selectedModel.api_key}
                              onChange={(e) =>
                                updateSelectedModel({ api_key: e.target.value })
                              }
                              placeholder="sk-... (leave blank if local or using global key)"
                              className="w-full h-8 pl-2.5 pr-8 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                            />
                            <button
                              type="button"
                              onClick={() => setShowKey((s) => !s)}
                              className="absolute right-2 top-1/2 -translate-y-1/2 text-[#666B73] hover:text-[#E8E6E1] cursor-pointer"
                            >
                              {showKey ? (
                                <EyeOff className="w-3.5 h-3.5" />
                              ) : (
                                <Eye className="w-3.5 h-3.5" />
                              )}
                            </button>
                          </div>
                        </label>
                      </div>
                    ) : (
                      <div className="px-3 py-2 rounded-[3px] bg-[#141517] border border-[#2B2E33] text-[11px] text-[#93979F]">
                        {selectedModel.provider_kind === 'opencode_cli' ? (
                          <>
                            Runs <code className="font-mono text-[#E8E6E1]">opencode run</code> with the providers you already set up in OpenCode (DeepSeek, GPT-OSS, or any open model). Choose <strong className="text-[#E8E6E1]">Fetch available models</strong> to list them, pick one, then <strong className="text-[#E8E6E1]">Test connection</strong>. Leave the model on default to use OpenCode&apos;s own choice.
                          </>
                        ) : (
                          <>
                            Runs headless via your local CLI subscription (zero separate API key needed). Click <strong className="text-[#E8E6E1]">Test connection</strong> below to verify login & log usage.
                          </>
                        )}
                      </div>
                    )}

                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between">
                        <span className="text-[#93979F]">Model ID</span>
                        <button
                          type="button"
                          onClick={handleDiscover}
                          disabled={discovering}
                          className="text-[11px] text-[#E5A00D] hover:underline flex items-center gap-1 cursor-pointer"
                        >
                          <RefreshCw
                            className={`w-3 h-3 ${discovering ? 'animate-spin' : ''}`}
                          />
                          <span>Fetch available models from endpoint</span>
                        </button>
                      </div>
                      <input
                        value={selectedModel.model_name}
                        onChange={(e) =>
                          updateSelectedModel({ model_name: e.target.value })
                        }
                        placeholder="e.g. anthropic/claude-sonnet-4, gemini-2.5-pro, gpt-4.1, qwen4:35b-a3b"
                        className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                      />
                      {discoverError && (
                        <p className="text-[11px] text-[#E06C75]">{discoverError}</p>
                      )}
                      {discoveredModels.length > 0 && (
                        <div className="max-h-28 overflow-y-auto bg-[#141517] border border-[#2B2E33] rounded-[3px] p-1.5 flex flex-wrap gap-1">
                          {discoveredModels.map((mid) => (
                            <button
                              key={mid}
                              type="button"
                              onClick={() => updateSelectedModel({ model_name: mid })}
                              className={`px-2 py-0.5 rounded-[2px] font-mono text-[10.5px] cursor-pointer border ${
                                selectedModel.model_name === mid
                                  ? 'bg-[#E5A00D]/20 border-[#E5A00D] text-[#E8E6E1]'
                                  : 'bg-[#1C1E21] border-[#2B2E33] text-[#93979F] hover:text-[#E8E6E1]'
                              }`}
                            >
                              {mid}
                            </button>
                          ))}
                        </div>
                      )}
                    </div>

                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 pt-1">
                      <label className="space-y-1">
                        <span className="text-[#93979F]">Intelligence tier</span>
                        <select
                          value={selectedModel.intelligence_mode}
                          onChange={(e) =>
                            updateSelectedModel({
                              intelligence_mode: e.target.value as IntelligenceMode,
                            })
                          }
                          className="w-full h-8 px-2 bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                        >
                          <option value="director">Director (smart full edit)</option>
                          <option value="router">Router (fast thin JSON)</option>
                          <option value="off">Off (pure Rust)</option>
                        </select>
                      </label>

                      <label className="space-y-1">
                        <span className="text-[#93979F]">Reasoning effort</span>
                        <select
                          value={selectedModel.reasoning_effort || 'high'}
                          onChange={(e) =>
                            updateSelectedModel({ reasoning_effort: e.target.value })
                          }
                          className="w-full h-8 px-2 bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                        >
                          <option value="low">Low</option>
                          <option value="medium">Medium</option>
                          <option value="high">High (recommended)</option>
                          <option value="xhigh">Extra High (agy)</option>
                          <option value="max">Max</option>
                        </select>
                      </label>

                      <div className="flex items-end pb-1.5">
                        <label className="flex items-center gap-2 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            checked={selectedModel.supports_vision}
                            onChange={(e) =>
                              updateSelectedModel({ supports_vision: e.target.checked })
                            }
                            className="accent-[#E5A00D]"
                          />
                          <span className="text-[#E8E6E1]">Keyframe vision</span>
                        </label>
                      </div>
                    </div>

                    {/* Live Connection Test */}
                    <div className="pt-2 border-t border-[#2B2E33] flex items-center justify-between gap-3">
                      <button
                        type="button"
                        onClick={handleTest}
                        disabled={testing}
                        className="h-8 px-3 rounded-[3px] bg-[#22252A] hover:bg-[#2C3037] border border-[#3A3E45] text-[#E8E6E1] flex items-center gap-1.5 cursor-pointer"
                      >
                        {testing ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin text-[#E5A00D]" />
                        ) : (
                          <Zap className="w-3.5 h-3.5 text-[#E5A00D]" />
                        )}
                        <span>Test connection</span>
                      </button>

                      {testResult && (
                        <div
                          className={`flex items-center gap-1.5 text-[11px] truncate ${
                            testResult.ok ? 'text-[#5DC284]' : 'text-[#E06C75]'
                          }`}
                        >
                          {testResult.ok ? (
                            <>
                              <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
                              <span className="truncate">
                                Connected ({testResult.latency_ms}ms): {testResult.reply}
                              </span>
                            </>
                          ) : (
                            <>
                              <AlertCircle className="w-3.5 h-3.5 shrink-0" />
                              <span className="truncate">{testResult.error}</span>
                            </>
                          )}
                        </div>
                      )}
                    </div>
                  </>
                )}
              </div>
            )}
          </div>
        ) : (
          /* Whisper & Skill Directories Tab */
          <div className="flex-1 overflow-y-auto p-4 space-y-4 text-xs">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label className="space-y-1">
                <span className="text-[#93979F]">Global fallback API key</span>
                <input
                  type="password"
                  value={draft.api_key}
                  onChange={(e) => setDraft({ ...draft, api_key: e.target.value })}
                  placeholder="Used when a model preset has no per-model key"
                  className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[#93979F]">Whisper transcription endpoint (optional)</span>
                <input
                  value={draft.whisper_base_url}
                  onChange={(e) =>
                    setDraft({ ...draft, whisper_base_url: e.target.value })
                  }
                  placeholder="https://api.groq.com/openai/v1 or http://127.0.0.1:8000/v1"
                  className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[#93979F]">Whisper API key</span>
                <input
                  type="password"
                  value={draft.whisper_api_key}
                  onChange={(e) =>
                    setDraft({ ...draft, whisper_api_key: e.target.value })
                  }
                  className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[#93979F]">Whisper model</span>
                <input
                  value={draft.whisper_model}
                  onChange={(e) =>
                    setDraft({ ...draft, whisper_model: e.target.value })
                  }
                  placeholder="whisper-1 or whisper-large-v3-turbo"
                  className="w-full h-8 px-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] rounded-[3px] text-[#E8E6E1] focus:outline-none"
                />
              </label>
            </div>

            <div className="pt-2 border-t border-[#2B2E33] space-y-2">
              <span className="text-[#93979F] block">
                Linked external skill directories (one folder path per line)
              </span>
              <textarea
                rows={4}
                value={draft.extra_skill_dirs.join('\n')}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    extra_skill_dirs: e.target.value
                      .split('\n')
                      .map((s) => s.trim())
                      .filter(Boolean),
                  })
                }
                placeholder="C:\Users\Way4U\path\to\craftee_flims_skills"
                className="w-full p-2.5 font-mono text-[11px] bg-[#141517] border border-[#2B2E33] rounded-[3px] text-[#E8E6E1] focus:outline-none"
              />
            </div>
          </div>
        )}

        {/* Footer */}
        <div className="h-12 shrink-0 px-4 border-t border-[#2B2E33] bg-[#141517] flex items-center justify-end gap-2">
          <button
            onClick={onClose}
            className="h-8 px-3 rounded-[3px] bg-[#1C1E21] hover:bg-[#25282D] border border-[#2B2E33] text-xs text-[#C8C7C2] cursor-pointer"
          >
            Cancel
          </button>
          <button
            onClick={handleSave}
            disabled={saving}
            className="h-8 px-4 rounded-[3px] bg-[#E5A00D] hover:bg-[#F0AE24] text-[#141517] font-medium text-xs cursor-pointer"
          >
            {saving ? 'Saving...' : 'Save configuration'}
          </button>
        </div>
      </div>
    </div>
  );
}
