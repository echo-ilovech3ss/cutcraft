import { useEffect, useState } from 'react';
import {
  X,
  Gauge,
  RotateCcw,
  Terminal,
  CheckCircle2,
  AlertCircle,
  RefreshCw,
} from 'lucide-react';
import type { UsageBudget, UsageSnapshot } from '../types';

interface UsageModalProps {
  open: boolean;
  usage: UsageSnapshot | null;
  onClose: () => void;
  onRefresh: () => Promise<void>;
  onUpdateBudget: (budget: UsageBudget) => Promise<void>;
  onReset: () => Promise<void>;
}

export function formatCompactTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

export function UsageModal({
  open,
  usage,
  onClose,
  onRefresh,
  onUpdateBudget,
  onReset,
}: UsageModalProps) {
  const [tokenLimit, setTokenLimit] = useState('500000');
  const [budgetUsd, setBudgetUsd] = useState('10');
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  useEffect(() => {
    if (open && usage) {
      setTokenLimit(String(usage.budget.daily_token_limit));
      setBudgetUsd(String(usage.budget.daily_budget_usd));
    }
  }, [open, usage]);

  if (!open || !usage) return null;

  const tokenPct = Math.min(
    100,
    Math.round((usage.today_total_tokens / Math.max(usage.budget.daily_token_limit, 1)) * 100)
  );
  const costPct = Math.min(
    100,
    Math.round((usage.today_cost_usd / Math.max(usage.budget.daily_budget_usd, 0.01)) * 100)
  );

  const handleSaveBudget = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onUpdateBudget({
        daily_budget_usd: parseFloat(budgetUsd) || 10,
        daily_token_limit: parseInt(tokenLimit, 10) || 500_000,
      });
    } finally {
      setSaving(false);
    }
  };

  const handleRefresh = async () => {
    setRefreshing(true);
    try {
      await onRefresh();
    } finally {
      setRefreshing(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/70 flex items-center justify-center p-4">
      <div className="w-full max-w-3xl max-h-[88vh] bg-[#181A1D] border border-[#32363D] rounded-[4px] flex flex-col overflow-hidden shadow-2xl">
        {/* Header */}
        <div className="h-11 shrink-0 px-4 border-b border-[#2B2E33] flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-semibold text-[#E8E6E1]">
            <Gauge className="w-4 h-4 text-[#E5A00D]" />
            <span>Usage meter</span>
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={handleRefresh}
              className="h-7 px-2 rounded-[2px] bg-[#22252A] hover:bg-[#2C3037] text-xs text-[#C8C7C2] flex items-center gap-1 cursor-pointer"
            >
              <RefreshCw className={`w-3 h-3 ${refreshing ? 'animate-spin' : ''}`} />
              <span>Refresh</span>
            </button>
            <button
              onClick={onReset}
              className="h-7 px-2 rounded-[2px] bg-[#22252A] hover:bg-[#E06C75]/20 text-xs text-[#93979F] hover:text-[#E06C75] flex items-center gap-1 cursor-pointer"
            >
              <RotateCcw className="w-3 h-3" />
              <span>Reset</span>
            </button>
            <button
              onClick={onClose}
              className="p-1 text-[#93979F] hover:text-[#E8E6E1] cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-4 space-y-5 text-xs">
          {/* Today's Gauges */}
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div className="bg-[#141517] border border-[#2B2E33] rounded-[3px] p-3 space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-[#93979F]">Today's tokens</span>
                <span className="font-mono text-sm text-[#E8E6E1] tabular-nums">
                  {formatCompactTokens(usage.today_total_tokens)}{' '}
                  <span className="text-[#666B73]">
                    / {formatCompactTokens(usage.budget.daily_token_limit)}
                  </span>
                </span>
              </div>
              <div className="h-2 bg-[#22252A] rounded-[2px] overflow-hidden">
                <div
                  style={{ width: `${tokenPct}%` }}
                  className={`h-full transition-all ${
                    tokenPct > 85 ? 'bg-[#E06C75]' : 'bg-[#E5A00D]'
                  }`}
                />
              </div>
              <div className="flex items-center justify-between font-mono text-[10.5px] text-[#666B73] tabular-nums">
                <span>In {formatCompactTokens(usage.today_input_tokens)}</span>
                <span>Out {formatCompactTokens(usage.today_output_tokens)}</span>
                <span>Think {formatCompactTokens(usage.today_thinking_tokens)}</span>
              </div>
            </div>

            <div className="bg-[#141517] border border-[#2B2E33] rounded-[3px] p-3 space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-[#93979F]">Today's estimated spend</span>
                <span className="font-mono text-sm text-[#E8E6E1] tabular-nums">
                  ${usage.today_cost_usd.toFixed(4)}{' '}
                  <span className="text-[#666B73]">
                    / ${usage.budget.daily_budget_usd.toFixed(2)}
                  </span>
                </span>
              </div>
              <div className="h-2 bg-[#22252A] rounded-[2px] overflow-hidden">
                <div
                  style={{ width: `${costPct}%` }}
                  className={`h-full transition-all ${
                    costPct > 85 ? 'bg-[#E06C75]' : 'bg-[#5DC284]'
                  }`}
                />
              </div>
              <div className="flex items-center justify-between font-mono text-[10.5px] text-[#666B73] tabular-nums">
                <span>Today: {usage.today_requests} calls</span>
                <span>
                  All-time: {formatCompactTokens(usage.all_time_total_tokens)} tok ($
                  {usage.all_time_cost_usd.toFixed(3)})
                </span>
              </div>
            </div>
          </div>

          {/* CLI Tools Status */}
          <div className="space-y-2">
            <p className="text-[#93979F] font-medium flex items-center gap-1.5">
              <Terminal className="w-3.5 h-3.5 text-[#E5A00D]" />
              <span>Local CLI providers</span>
            </p>
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
              {usage.cli_tools.map((cli) => (
                <div
                  key={cli.binary}
                  className="bg-[#141517] border border-[#2B2E33] rounded-[3px] p-2.5"
                >
                  <div className="flex items-center justify-between gap-1 mb-1">
                    <span className="font-medium text-[#E8E6E1] truncate">{cli.name}</span>
                    {cli.installed ? (
                      <CheckCircle2 className="w-3.5 h-3.5 text-[#5DC284] shrink-0" />
                    ) : (
                      <AlertCircle className="w-3.5 h-3.5 text-[#E06C75] shrink-0" />
                    )}
                  </div>
                  <p className="text-[10.5px] text-[#93979F] leading-snug">{cli.note}</p>
                </div>
              ))}
            </div>
          </div>

          {/* Meter Ceiling Controls */}
          <form
            onSubmit={handleSaveBudget}
            className="bg-[#141517] border border-[#2B2E33] rounded-[3px] p-3 flex flex-wrap items-end gap-3"
          >
            <label className="space-y-1 flex-1 min-w-[140px]">
              <span className="text-[11px] text-[#93979F]">Daily token meter ceiling</span>
              <input
                type="number"
                min={10000}
                step={50000}
                value={tokenLimit}
                onChange={(e) => setTokenLimit(e.target.value)}
                className="w-full h-7 px-2 font-mono text-[11px] bg-[#1C1E21] border border-[#2B2E33] rounded-[2px] text-[#E8E6E1] focus:outline-none focus:border-[#E5A00D]"
              />
            </label>
            <label className="space-y-1 flex-1 min-w-[140px]">
              <span className="text-[11px] text-[#93979F]">Daily USD meter ceiling</span>
              <input
                type="number"
                min={0.5}
                step={1}
                value={budgetUsd}
                onChange={(e) => setBudgetUsd(e.target.value)}
                className="w-full h-7 px-2 font-mono text-[11px] bg-[#1C1E21] border border-[#2B2E33] rounded-[2px] text-[#E8E6E1] focus:outline-none focus:border-[#E5A00D]"
              />
            </label>
            <button
              type="submit"
              disabled={saving}
              className="h-7 px-3 rounded-[2px] bg-[#22252A] hover:bg-[#2C3037] border border-[#3A3E45] text-[#E8E6E1] cursor-pointer"
            >
              {saving ? 'Updating...' : 'Update meter'}
            </button>
          </form>

          {/* Per-Model Breakdown */}
          {usage.by_model.length > 0 && (
            <div className="space-y-1.5">
              <p className="text-[#93979F] font-medium">Breakdown by model</p>
              <div className="border border-[#2B2E33] rounded-[3px] overflow-hidden">
                <table className="w-full text-left border-collapse">
                  <thead className="bg-[#141517] text-[10.5px] text-[#666B73]">
                    <tr className="border-b border-[#2B2E33]">
                      <th className="py-1.5 px-2.5 font-medium">Model</th>
                      <th className="py-1.5 px-2.5 font-medium">Provider</th>
                      <th className="py-1.5 px-2.5 font-medium text-right">Calls</th>
                      <th className="py-1.5 px-2.5 font-medium text-right">Tokens</th>
                      <th className="py-1.5 px-2.5 font-medium text-right">Est. USD</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[#22252A] font-mono text-[11px] tabular-nums">
                    {usage.by_model.map((m) => (
                      <tr key={`${m.provider_kind}-${m.model_name}`}>
                        <td className="py-1.5 px-2.5 text-[#E8E6E1]">{m.model_name}</td>
                        <td className="py-1.5 px-2.5 text-[#93979F]">{m.provider_kind}</td>
                        <td className="py-1.5 px-2.5 text-right text-[#C8C7C2]">{m.requests}</td>
                        <td className="py-1.5 px-2.5 text-right text-[#E8E6E1]">
                          {formatCompactTokens(m.total_tokens)}
                        </td>
                        <td className="py-1.5 px-2.5 text-right text-[#5DC284]">
                          ${m.cost_usd.toFixed(4)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {/* Recent Calls Log */}
          <div className="space-y-1.5">
            <p className="text-[#93979F] font-medium">
              Recent calls ({usage.recent_events.length})
            </p>
            {usage.recent_events.length === 0 ? (
              <p className="text-[#666B73]">
                No AI calls recorded yet. Run a timeline or click Test connection in Models & APIs.
              </p>
            ) : (
              <div className="border border-[#2B2E33] rounded-[3px] divide-y divide-[#22252A] max-h-44 overflow-y-auto">
                {usage.recent_events.map((ev, i) => (
                  <div
                    key={`${ev.timestamp}-${i}`}
                    className="px-2.5 py-1.5 flex items-center justify-between gap-2 font-mono text-[10.5px] tabular-nums"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={`w-1.5 h-1.5 rounded-full shrink-0 ${
                          ev.ok ? 'bg-[#5DC284]' : 'bg-[#E06C75]'
                        }`}
                      />
                      <span className="text-[#E8E6E1] truncate">{ev.model_name}</span>
                      <span className="text-[#666B73]">
                        {ev.phase}/{ev.reasoning_effort}
                      </span>
                    </div>
                    <div className="flex items-center gap-3 shrink-0 text-[#93979F]">
                      <span>
                        {formatCompactTokens(
                          ev.input_tokens + ev.output_tokens + ev.thinking_tokens
                        )}{' '}
                        tok
                      </span>
                      <span>{(ev.duration_ms / 1000).toFixed(1)}s</span>
                      <span className="text-[#E5A00D]">${ev.cost_usd.toFixed(4)}</span>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
