import { useState } from 'react';
import { FolderPlus, X } from 'lucide-react';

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
  const [path, setPath] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!path.trim()) return;
    setSubmitting(true);
    setError(null);
    try {
      await onAddPath(path.trim());
      setPath('');
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Could not link folder');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/70 flex items-center justify-center p-4">
      <form
        onSubmit={handleSubmit}
        className="w-full max-w-lg bg-[#181A1D] border border-[#32363D] rounded-[4px] overflow-hidden shadow-2xl"
      >
        <div className="h-11 px-4 border-b border-[#2B2E33] flex items-center justify-between">
          <div className="flex items-center gap-2 text-sm font-medium text-[#E8E6E1]">
            <FolderPlus className="w-4 h-4 text-[#E5A00D]" />
            <span>Link external skill folder</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 text-[#93979F] hover:text-[#E8E6E1] cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 space-y-3 text-xs">
          <p className="text-[#93979F] leading-relaxed">
            Point CutCraft to any folder on your laptop containing a{' '}
            <span className="font-mono text-[#E8E6E1]">SKILL.md</span> (such as your Craftee Flims Roblox skill). Subfolders are scanned automatically and registered as slash commands.
          </p>

          <input
            autoFocus
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="C:\Users\Way4U\path\to\your-skill-folder"
            className="w-full h-9 px-3 font-mono text-[11.5px] bg-[#141517] border border-[#2B2E33] focus:border-[#E5A00D] rounded-[3px] text-[#E8E6E1] focus:outline-none"
          />

          {error && <p className="text-[#E06C75]">{error}</p>}

          {existingPaths.length > 0 && (
            <div className="pt-2 border-t border-[#2B2E33]">
              <p className="text-[11px] text-[#666B73] mb-1">Currently linked</p>
              <div className="space-y-1 font-mono text-[11px] text-[#93979F]">
                {existingPaths.map((p) => (
                  <div key={p} className="truncate bg-[#141517] px-2 py-1 rounded-[2px]">
                    {p}
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        <div className="h-12 px-4 border-t border-[#2B2E33] bg-[#141517] flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="h-8 px-3 rounded-[3px] bg-[#1C1E21] border border-[#2B2E33] text-xs text-[#C8C7C2] cursor-pointer"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={submitting || !path.trim()}
            className="h-8 px-4 rounded-[3px] bg-[#E5A00D] hover:bg-[#F0AE24] disabled:opacity-40 text-[#141517] font-medium text-xs cursor-pointer"
          >
            {submitting ? 'Linking...' : 'Link folder'}
          </button>
        </div>
      </form>
    </div>
  );
}
