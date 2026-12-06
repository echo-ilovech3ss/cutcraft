import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  Bot,
  CheckCircle2,
  Clock,
  Loader2,
  MinusCircle,
  Timer,
  User,
  XCircle,
} from 'lucide-react';
import type { JobState, StepStatus } from '../types';
import { formatSeconds } from '../api';

interface WorkflowProgressCardProps {
  job: JobState;
}

function stepBadge(status: StepStatus, progressPct: number) {
  switch (status) {
    case 'done':
      return {
        icon: <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400 shrink-0" />,
        label: 'Done ✓',
        cardCls: 'border-emerald-500/35 bg-emerald-500/8',
        badgeCls: 'text-emerald-300 bg-emerald-500/15 border-emerald-500/30',
        barCls: 'bg-emerald-400',
      };
    case 'working':
      return {
        icon: <Loader2 className="w-3.5 h-3.5 text-indigo-400 animate-spin shrink-0" />,
        label: `Working ${progressPct}%`,
        cardCls: 'border-indigo-500/50 bg-indigo-500/10 shadow-sm shadow-indigo-500/15',
        badgeCls: 'text-indigo-200 bg-indigo-500/20 border-indigo-400/40',
        barCls: 'bg-indigo-400',
      };
    case 'failed':
      return {
        icon: <XCircle className="w-3.5 h-3.5 text-rose-400 shrink-0" />,
        label: 'Failed',
        cardCls: 'border-rose-500/45 bg-rose-500/10',
        badgeCls: 'text-rose-300 bg-rose-500/15 border-rose-500/35',
        barCls: 'bg-rose-400',
      };
    case 'skipped':
      return {
        icon: <MinusCircle className="w-3.5 h-3.5 text-zinc-500 shrink-0" />,
        label: 'Skipped',
        cardCls: 'border-[#222736] bg-[#12151f]/60 opacity-75',
        badgeCls: 'text-zinc-400 bg-zinc-800/80 border-zinc-700',
        barCls: 'bg-zinc-600',
      };
    default:
      return {
        icon: <Clock className="w-3.5 h-3.5 text-zinc-500 shrink-0" />,
        label: 'Waiting',
        cardCls: 'border-[#222736] bg-[#131620]',
        badgeCls: 'text-zinc-400 bg-[#1a1e2b] border-[#293045]',
        barCls: 'bg-zinc-700',
      };
  }
}

export function WorkflowProgressCard({ job }: WorkflowProgressCardProps) {
  const isRunning = job.status === 'running' || job.status === 'queued';
  const [liveElapsed, setLiveElapsed] = useState(job.elapsed_sec);

  useEffect(() => {
    setLiveElapsed(job.elapsed_sec);
    if (!isRunning) return;

    const createdMs = Date.parse(job.created_at);
    const tick = () => {
      if (!Number.isNaN(createdMs)) {
        const diff = Math.max(job.elapsed_sec, (Date.now() - createdMs) / 1000);
        setLiveElapsed(diff);
      } else {
        setLiveElapsed((prev) => prev + 0.1);
      }
    };
    tick();
    const timer = window.setInterval(tick, 100);
    return () => window.clearInterval(timer);
  }, [job.id, job.elapsed_sec, job.created_at, isRunning]);

  const totalSteps = job.steps.length;
  const completedSteps = job.steps.filter(
    (s) => s.status === 'done' || s.status === 'skipped'
  ).length;

  const summaryEntries = job.analysis_summary
    ? Object.entries(job.analysis_summary).filter(
        ([, v]) => typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean'
      )
    : [];

  return (
    <div className="space-y-4">
      {/* User Prompt Bubble */}
      <div className="flex items-start justify-end gap-3">
        <div className="max-w-2xl rounded-2xl rounded-tr-sm bg-[#1a1f2e] border border-[#2a3147] px-4 py-3 text-sm text-zinc-100 shadow-sm">
          <div className="flex items-center gap-2 mb-1">
            <span className="text-[10.5px] font-mono px-1.5 py-0.5 rounded bg-indigo-500/20 border border-indigo-400/30 text-indigo-200">
              {job.skill_name}
            </span>
            <span className="text-[11px] text-zinc-500">{job.model}</span>
          </div>
          <p className="whitespace-pre-wrap break-words leading-relaxed">{job.prompt}</p>
        </div>
        <div className="w-8 h-8 rounded-full bg-[#1e2334] border border-[#2f3750] flex items-center justify-center shrink-0 mt-0.5">
          <User className="w-4 h-4 text-zinc-300" />
        </div>
      </div>

      {/* Assistant + Live Workflow Card */}
      <div className="flex items-start gap-3">
        <div className="w-8 h-8 rounded-full bg-indigo-500/15 border border-indigo-500/35 flex items-center justify-center shrink-0 mt-0.5">
          <Bot className="w-4 h-4 text-indigo-300" />
        </div>

        <div className="flex-1 min-w-0 space-y-3">
          {/* Assistant Message */}
          {job.assistant_message && (
            <div className="text-sm text-zinc-200 leading-relaxed whitespace-pre-wrap">
              {job.assistant_message}
            </div>
          )}

          {/* Live Step Progress Card */}
          <div className="rounded-xl bg-[#11141d] border border-[#222738] p-4 space-y-3.5 shadow-lg shadow-black/25">
            {/* Header Row */}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                {isRunning ? (
                  <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-indigo-500/15 border border-indigo-400/35 text-[11px] font-medium text-indigo-200">
                    <Loader2 className="w-3 h-3 animate-spin" />
                    Running Pipeline
                  </span>
                ) : job.status === 'completed' ? (
                  <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-500/35 text-[11px] font-medium text-emerald-300">
                    <CheckCircle2 className="w-3 h-3" />
                    Completed
                  </span>
                ) : (
                  <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-rose-500/15 border border-rose-500/35 text-[11px] font-medium text-rose-300">
                    <XCircle className="w-3 h-3" />
                    Failed
                  </span>
                )}

                <span className="text-xs font-medium text-zinc-300 tabular-nums">
                  {completedSteps}/{totalSteps} steps done
                </span>
              </div>

              <div className="flex items-center gap-1.5 text-xs font-mono text-zinc-400 tabular-nums">
                <Timer className="w-3.5 h-3.5 text-zinc-500" />
                <span>{formatSeconds(liveElapsed)}</span>
              </div>
            </div>

            {/* Horizontal Scrollable Step Cards */}
            <div className="flex gap-2.5 overflow-x-auto pb-1.5">
              {job.steps.map((step, idx) => {
                const ui = stepBadge(step.status, step.progress_pct);
                const pct =
                  step.status === 'done'
                    ? 100
                    : step.status === 'working'
                      ? Math.max(8, step.progress_pct)
                      : 0;
                return (
                  <div
                    key={step.id}
                    className={`w-[200px] shrink-0 rounded-lg border p-3 flex flex-col justify-between gap-2 transition-all ${ui.cardCls}`}
                  >
                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between gap-1.5">
                        <span className="text-[10px] font-mono text-zinc-500">
                          STEP {idx + 1}
                        </span>
                        <span
                          className={`inline-flex items-center gap-1 text-[10px] font-medium px-1.5 py-0.5 rounded border tabular-nums ${ui.badgeCls}`}
                        >
                          {ui.icon}
                          {ui.label}
                        </span>
                      </div>
                      <div className="text-xs font-medium text-zinc-100 leading-snug">
                        {step.label}
                      </div>
                      {step.detail && (
                        <p className="text-[10.5px] text-zinc-400 line-clamp-2 leading-snug">
                          {step.detail}
                        </p>
                      )}
                    </div>

                    {/* Progress bar */}
                    <div className="h-1 w-full rounded-full bg-[#1a1f2d] overflow-hidden">
                      <div
                        className={`h-full rounded-full transition-all duration-300 ${ui.barCls}`}
                        style={{ width: `${pct}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Optional Analysis Summary Chips */}
            {summaryEntries.length > 0 && (
              <div className="flex flex-wrap gap-1.5 pt-1 border-t border-[#1d2232]">
                {summaryEntries.slice(0, 8).map(([key, val]) => (
                  <span
                    key={key}
                    className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded bg-[#161a26] border border-[#242a3d] text-[10.5px]"
                  >
                    <span className="text-zinc-500">{key.replace(/_/g, ' ')}:</span>
                    <span className="font-mono text-zinc-200">{String(val)}</span>
                  </span>
                ))}
              </div>
            )}

            {/* Error Banner */}
            {job.error && (
              <div className="flex items-start gap-2 rounded-lg bg-rose-500/10 border border-rose-500/35 px-3 py-2.5 text-xs text-rose-200">
                <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
                <span className="break-words">{job.error}</span>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
