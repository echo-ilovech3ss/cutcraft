import { SlidersHorizontal, Radio, Film, Sparkles, Cpu, Terminal, Gauge } from 'lucide-react';
import type { AppConfig, BridgeStatus, JobState, UsageSnapshot } from '../types';
import { formatCompactTokens } from './UsageModal';

interface TopBarProps {
  config: AppConfig | null;
  activeJob: JobState | null;
  bridgeStatus: BridgeStatus;
  usage: UsageSnapshot | null;
  savingModel: boolean;
  onSelectModel: (modelId: string) => void;
  onOpenSettings: () => void;
  onOpenUsage: () => void;
}

export function TopBar({
  config,
  activeJob,
  bridgeStatus,
  usage,
  savingModel,
  onSelectModel,
  onOpenSettings,
  onOpenUsage,
}: TopBarProps) {
  const activePreset = config?.models.find((m) => m.id === config.active_model_id);
  const tl = activeJob?.timeline;
  const premiereOnline = bridgeStatus.connected_clients > 0;
  const isCli =
    activePreset?.provider_kind === 'agy_cli' ||
    activePreset?.provider_kind === 'claude_cli' ||
    activePreset?.provider_kind === 'gemini_cli';

  const tokenPct = usage
    ? Math.min(
        100,
        Math.round(
          (usage.today_total_tokens / Math.max(usage.budget.daily_token_limit, 1)) * 100
        )
      )
    : 0;

  return (
    <header className="h-11 shrink-0 bg-[#181A1D] border-b border-[#2B2E33] px-3 flex items-center justify-between gap-3 select-none">
      {/* Left: Brand & Active Sequence */}
      <div className="flex items-center gap-3 min-w-0">
        <div className="flex items-center gap-2 pr-3 border-r border-[#2B2E33]">
          <span className="w-2 h-2 rounded-full bg-[#E5A00D]" />
          <span className="text-[13px] font-semibold tracking-tight text-[#E8E6E1]">
            CutCraft
          </span>
        </div>

        <div className="flex items-center gap-2 min-w-0 text-xs text-[#93979F]">
          <Film className="w-3.5 h-3.5 text-[#666B73] shrink-0" />
          <span className="truncate text-[#E8E6E1] font-medium">
            {tl ? tl.name : 'Untitled sequence'}
          </span>
          {tl && (
            <span className="font-mono text-[11px] text-[#93979F] tabular-nums hidden sm:inline">
              {tl.width}×{tl.height} {tl.fps.toFixed(0)}fps
            </span>
          )}
        </div>
      </div>

      {/* Right: Usage Meter + Model Switcher + Models/APIs + Premiere Bridge */}
      <div className="flex items-center gap-2">
        {/* Live Usage Meter Button */}
        <button
          onClick={onOpenUsage}
          title="Open Usage Meter & CLI status"
          className="h-7 px-2.5 rounded-[3px] bg-[#141517] hover:bg-[#1E2025] border border-[#2B2E33] flex items-center gap-2 cursor-pointer transition-colors"
        >
          <Gauge className="w-3.5 h-3.5 text-[#E5A00D] shrink-0" />
          <div className="hidden md:flex flex-col gap-0.5 min-w-[68px]">
            <div className="flex items-center justify-between gap-2 font-mono text-[10px] leading-none tabular-nums">
              <span className="text-[#E8E6E1]">
                {usage ? `${formatCompactTokens(usage.today_total_tokens)} tok` : '0 tok'}
              </span>
              <span className="text-[#93979F]">
                ${usage ? usage.today_cost_usd.toFixed(2) : '0.00'}
              </span>
            </div>
            <div className="h-1 bg-[#25282D] rounded-[1px] overflow-hidden">
              <div
                style={{ width: `${tokenPct}%` }}
                className={`h-full ${tokenPct > 85 ? 'bg-[#E06C75]' : 'bg-[#E5A00D]'}`}
              />
            </div>
          </div>
        </button>

        {/* Active Model & Reasoning Switcher */}
        <div className="flex items-center bg-[#141517] border border-[#2B2E33] rounded-[3px] h-7 px-2 gap-1.5">
          {isCli ? (
            <Terminal className="w-3 h-3 text-[#E5A00D] shrink-0" />
          ) : activePreset?.intelligence_mode === 'director' ? (
            <Sparkles className="w-3 h-3 text-[#E5A00D] shrink-0" />
          ) : (
            <Cpu className="w-3 h-3 text-[#93979F] shrink-0" />
          )}
          <select
            aria-label="Active AI model"
            value={config?.active_model_id ?? ''}
            disabled={!config || savingModel}
            onChange={(e) => onSelectModel(e.target.value)}
            className="bg-transparent text-xs text-[#E8E6E1] focus:outline-none cursor-pointer max-w-[235px] truncate"
          >
            {(config?.models ?? []).map((m) => (
              <option key={m.id} value={m.id} className="bg-[#1C1E21] text-[#E8E6E1]">
                {m.label}
              </option>
            ))}
          </select>
          {activePreset && activePreset.provider_kind !== 'deterministic' && (
            <span className="text-[10px] font-mono px-1.5 py-0.5 rounded-[2px] bg-[#22252A] text-[#93979F] hidden lg:inline">
              {activePreset.reasoning_effort}
            </span>
          )}
        </div>

        <button
          onClick={onOpenSettings}
          className="h-7 px-2.5 rounded-[3px] bg-[#1C1E21] hover:bg-[#25282D] border border-[#2B2E33] text-xs text-[#E8E6E1] flex items-center gap-1.5 transition-colors cursor-pointer"
        >
          <SlidersHorizontal className="w-3.5 h-3.5 text-[#93979F]" />
          <span>Models & APIs</span>
        </button>

        <div
          title={
            premiereOnline
              ? `Premiere Pro UXP connected (${bridgeStatus.connected_clients})`
              : 'Premiere Pro UXP plugin offline — XML export still works anytime'
          }
          className={`h-7 px-2 rounded-[3px] border text-[11px] flex items-center gap-1.5 ${
            premiereOnline
              ? 'bg-[#3F7D58]/15 border-[#3F7D58]/40 text-[#9AD4AF]'
              : 'bg-[#141517] border-[#2B2E33] text-[#93979F]'
          }`}
        >
          <Radio
            className={`w-3 h-3 ${premiereOnline ? 'text-[#5DC284]' : 'text-[#666B73]'}`}
          />
          <span className="hidden xl:inline">
            {premiereOnline ? 'Premiere live' : 'Premiere XML'}
          </span>
        </div>
      </div>
    </header>
  );
}
