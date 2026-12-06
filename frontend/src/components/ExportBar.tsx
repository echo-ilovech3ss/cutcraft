import { useState } from 'react';
import {
  CheckCircle2,
  Code2,
  Download,
  FileCode,
  FileJson,
  FileText,
  Film,
  Loader2,
  Send,
  AlertCircle,
} from 'lucide-react';
import type { JobExports } from '../types';
import { api } from '../api';

interface ExportBarProps {
  jobId: string;
  exports: JobExports;
}

export function ExportBar({ jobId, exports }: ExportBarProps) {
  const [sending, setSending] = useState(false);
  const [feedback, setFeedback] = useState<{
    ok: boolean;
    text: string;
  } | null>(null);

  const handleSendToPremiere = async () => {
    setSending(true);
    setFeedback(null);
    try {
      const res = await api.sendToPremiere(jobId);
      setFeedback({
        ok: res.sent_to_clients > 0,
        text: res.message,
      });
    } catch (err) {
      setFeedback({
        ok: false,
        text: err instanceof Error ? err.message : 'Failed to send to Premiere Pro',
      });
    } finally {
      setSending(false);
    }
  };

  const downloadItems: Array<{
    kind:
      | 'premiere_xml'
      | 'otio_json'
      | 'extendscript_jsx'
      | 'captions_srt'
      | 'timeline_json';
    label: string;
    ext: string;
    available: boolean;
    icon: React.ReactNode;
  }> = [
    {
      kind: 'premiere_xml',
      label: 'Premiere XML',
      ext: '.xml',
      available: Boolean(exports.premiere_xml),
      icon: <Film className="w-3.5 h-3.5 text-indigo-300" />,
    },
    {
      kind: 'otio_json',
      label: 'DaVinci / OTIO',
      ext: '.otio',
      available: Boolean(exports.otio_json),
      icon: <FileCode className="w-3.5 h-3.5 text-cyan-300" />,
    },
    {
      kind: 'extendscript_jsx',
      label: 'ExtendScript',
      ext: '.jsx',
      available: Boolean(exports.extendscript_jsx),
      icon: <Code2 className="w-3.5 h-3.5 text-violet-300" />,
    },
    {
      kind: 'captions_srt',
      label: 'Captions',
      ext: '.srt',
      available: Boolean(exports.captions_srt),
      icon: <FileText className="w-3.5 h-3.5 text-amber-300" />,
    },
    {
      kind: 'timeline_json',
      label: 'Timeline IR',
      ext: '.json',
      available: Boolean(exports.timeline_json),
      icon: <FileJson className="w-3.5 h-3.5 text-emerald-300" />,
    },
  ];

  return (
    <div className="rounded-xl bg-[#11141d] border border-[#23283a] p-3.5 space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        {/* Primary 1-Click Send to Premiere Pro */}
        <button
          onClick={handleSendToPremiere}
          disabled={sending || !exports.premiere_xml}
          className="inline-flex items-center gap-2 px-3.5 py-2 rounded-lg bg-gradient-to-r from-indigo-600 to-violet-600 hover:from-indigo-500 hover:to-violet-500 text-xs font-semibold text-white shadow-md shadow-indigo-600/20 transition-all cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
        >
          {sending ? (
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
          ) : (
            <Send className="w-3.5 h-3.5" />
          )}
          <span>Send to Premiere Pro</span>
        </button>

        <div className="h-5 w-px bg-[#24293b] hidden sm:block mx-0.5" />

        {/* Download Buttons */}
        {downloadItems.map((item) =>
          item.available ? (
            <a
              key={item.kind}
              href={api.downloadUrl(jobId, item.kind)}
              download
              className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg bg-[#171b27] hover:bg-[#1f2536] border border-[#283047] text-xs font-medium text-zinc-200 hover:text-white transition-colors"
            >
              {item.icon}
              <span>{item.label}</span>
              <span className="text-[10px] font-mono text-zinc-400">({item.ext})</span>
              <Download className="w-3 h-3 text-zinc-500 ml-0.5" />
            </a>
          ) : (
            <span
              key={item.kind}
              className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg bg-[#12151f] border border-[#1d2230] text-xs font-medium text-zinc-600 cursor-not-allowed"
            >
              {item.icon}
              <span>{item.label}</span>
              <span className="text-[10px] font-mono">({item.ext})</span>
            </span>
          )
        )}
      </div>

      {/* Premiere Bridge Feedback */}
      {feedback && (
        <div
          className={`flex items-start gap-2 rounded-lg px-3 py-2 text-xs border ${
            feedback.ok
              ? 'bg-emerald-500/10 border-emerald-500/35 text-emerald-200'
              : 'bg-amber-500/10 border-amber-500/35 text-amber-200'
          }`}
        >
          {feedback.ok ? (
            <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
          ) : (
            <AlertCircle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
          )}
          <span className="break-all">{feedback.text}</span>
        </div>
      )}
    </div>
  );
}
