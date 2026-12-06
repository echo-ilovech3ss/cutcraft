import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, Cpu, Settings2, Sparkles } from 'lucide-react';
import type { AppConfig, ModelPreset } from '../types';

interface TopBarProps {
  config: AppConfig | null;
  savingModel: boolean;
  onSelectModel: (modelId: string) => void;
  onOpenSettings: () => void;
}

export function TopBar({
  config,
  savingModel,
  onSelectModel,
  onOpenSettings,
}: TopBarProps) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const handleClick = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', handleClick);
    return () => document.removeEventListener('mousedown', handleClick);
  }, []);

  const models: ModelPreset[] = config?.models ?? [];
  const active =
    models.find((m) => m.id === config?.active_model_id) ?? models[0] ?? null;

  return (
    <header className="h-14 shrink-0 px-5 border-b border-[#1f2330] bg-[#0e1016]/95 backdrop-blur flex items-center justify-between gap-4 z-20">
      <div className="flex items-center gap-3 min-w-0">
        {/* Model Selector Dropdown */}
        <div className="relative" ref={menuRef}>
          <button
            onClick={() => setOpen((v) => !v)}
            disabled={!config || savingModel}
            className="flex items-center gap-2.5 px-3 py-1.5 rounded-lg bg-[#151823] hover:bg-[#1a1f2e] border border-[#262c3f] transition-colors cursor-pointer disabled:opacity-60"
          >
            <div className="w-5 h-5 rounded bg-indigo-500/15 border border-indigo-500/30 flex items-center justify-center">
              {active?.id === 'deterministic-rust' ? (
                <Cpu className="w-3 h-3 text-orange-400" />
              ) : (
                <Sparkles className="w-3 h-3 text-indigo-400" />
              )}
            </div>
            <div className="text-left">
              <div className="text-xs font-medium text-zinc-100 leading-tight max-w-[240px] truncate">
                {active ? active.label : 'Loading engine...'}
              </div>
              {active && (
                <div className="text-[10px] text-zinc-500 leading-tight">
                  {active.provider}
                </div>
              )}
            </div>
            <ChevronDown
              className={`w-3.5 h-3.5 text-zinc-400 transition-transform ${
                open ? 'rotate-180' : ''
              }`}
            />
          </button>

          {open && models.length > 0 && (
            <div className="absolute left-0 mt-2 w-[360px] rounded-xl bg-[#141722] border border-[#293045] shadow-2xl shadow-black/60 p-1.5 z-50">
              <div className="px-2.5 py-1.5 text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                Planner & Engine Model
              </div>
              <div className="space-y-1">
                {models.map((preset) => {
                  const isActive = preset.id === active?.id;
                  return (
                    <button
                      key={preset.id}
                      onClick={() => {
                        setOpen(false);
                        if (!isActive) {
                          onSelectModel(preset.id);
                        }
                      }}
                      className={`w-full text-left px-2.5 py-2 rounded-lg transition-colors cursor-pointer flex items-start justify-between gap-2 ${
                        isActive
                          ? 'bg-indigo-500/15 border border-indigo-500/40'
                          : 'border border-transparent hover:bg-[#1c2130]'
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="text-xs font-medium text-zinc-100 truncate">
                            {preset.label}
                          </span>
                          <span className="text-[10px] px-1.5 py-0.5 rounded bg-[#0d0f16] border border-[#252b3d] text-zinc-400 shrink-0">
                            {preset.provider}
                          </span>
                        </div>
                        <p className="text-[11px] text-zinc-400 mt-0.5 leading-snug">
                          {preset.note}
                        </p>
                      </div>
                      {isActive && (
                        <Check className="w-4 h-4 text-indigo-400 shrink-0 mt-0.5" />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Right actions */}
      <div className="flex items-center gap-2">
        <button
          onClick={onOpenSettings}
          className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-[#151823] hover:bg-[#1c2030] border border-[#262c3f] text-xs font-medium text-zinc-300 hover:text-white transition-colors cursor-pointer"
        >
          <Settings2 className="w-3.5 h-3.5 text-zinc-400" />
          <span>Settings</span>
        </button>
      </div>
    </header>
  );
}
