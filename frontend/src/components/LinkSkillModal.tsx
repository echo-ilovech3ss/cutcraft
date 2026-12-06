import { useEffect, useState } from 'react';
import { FolderPlus, Loader2, X } from 'lucide-react';

interface LinkSkillModalProps {
  open: boolean;
  existingPaths: string[];
  onClose: () => void;
  onAddPath: (path: string) => Promise<void>;
}

export function LinkSkillModal({
  open,
  existingPaths,
  onClose,
  onAddPath,
}: LinkSkillModalProps) {
  const [pathInput, setPathInput] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setPathInput('');
      setError(null);
    }
  }, [open]);

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = pathInput.trim();
    if (!trimmed) {
      setError('Please enter a local folder path.');
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await onAddPath(trimmed);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to link skill folder');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4">
      <div className="w-full max-w-md rounded-2xl bg-[#131620] border border-[#272d40] shadow-2xl overflow-hidden">
        <div className="px-5 py-4 border-b border-[#222738] flex items-center justify-between">
          <div className="flex items-center gap-2">
            <FolderPlus className="w-4 h-4 text-indigo-400" />
            <h2 className="text-sm font-semibold text-zinc-100">Link Skill Folder</h2>
          </div>
          <button
            onClick={onClose}
            className="p-1.5 rounded-lg hover:bg-[#1e2333] text-zinc-400 hover:text-zinc-200 cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="p-5 space-y-4">
          <p className="text-xs text-zinc-400 leading-relaxed">
            Drop in your Craftee Films / Roblox skill folder or any{' '}
            <code className="px-1 py-0.5 rounded bg-[#0c0e14] border border-[#252b3d] text-indigo-300 font-mono text-[11px]">
              SKILL.md
            </code>{' '}
            directory
          </p>

          {error && (
            <div className="rounded-lg bg-rose-500/10 border border-rose-500/30 px-3 py-2 text-xs text-rose-300">
              {error}
            </div>
          )}

          <div>
            <label className="block text-[11px] font-medium text-zinc-400 mb-1.5">
              Local Directory Path
            </label>
            <input
              type="text"
              autoFocus
              value={pathInput}
              onChange={(e) => setPathInput(e.target.value)}
              placeholder="C:\Users\Way4U\skills\craftee-films"
              className="w-full rounded-lg bg-[#0c0e14] border border-[#252b3d] px-3 py-2.5 text-xs font-mono text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-indigo-500"
            />
          </div>

          {existingPaths.length > 0 && (
            <div className="space-y-1">
              <div className="text-[10px] uppercase tracking-wider font-semibold text-zinc-500">
                Linked Folders
              </div>
              <div className="max-h-24 overflow-y-auto space-y-1">
                {existingPaths.map((p) => (
                  <div
                    key={p}
                    className="px-2.5 py-1.5 rounded bg-[#0c0e14] border border-[#1f2433] text-[11px] font-mono text-zinc-400 truncate"
                  >
                    {p}
                  </div>
                ))}
              </div>
            </div>
          )}

          <div className="flex items-center justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3.5 py-2 rounded-lg bg-[#191d29] hover:bg-[#232838] text-xs font-medium text-zinc-300 cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="px-4 py-2 rounded-lg bg-indigo-600 hover:bg-indigo-500 text-xs font-medium text-white flex items-center gap-1.5 cursor-pointer disabled:opacity-60"
            >
              {submitting ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <FolderPlus className="w-3.5 h-3.5" />
              )}
              <span>{submitting ? 'Scanning...' : 'Link Folder'}</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
