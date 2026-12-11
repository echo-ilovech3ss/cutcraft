#!/usr/bin/env python3
"""Transcribe a clip with word-level timestamps.

    python kit/transcribe.py <video> [--out file.json] [--language en]

Uses Groq Whisper (`whisper-large-v3`) when GROQ_API_KEY is set, and automatically
falls back to local Parakeet ONNX (`kit/words.py`) or `faster-whisper` when offline
or when GROQ_API_KEY is unset. Writes <video dir>/<stem>.transcript.json.
"""
import argparse
import glob
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

MODEL = 'whisper-large-v3'
CHUNK = 600
PROMPT = 'Um, so, uh, the the thing is, wait, okay. So, like, verbatim.'
KIT = Path(__file__).resolve().parent


def duration(video):
    return float(subprocess.check_output([
        'ffprobe', '-v', 'error', '-show_entries', 'format=duration',
        '-of', 'default=nw=1:nk=1', str(video),
    ]))


def audio(video, dst, start, dur):
    subprocess.run([
        'ffmpeg', '-v', 'error', '-y', '-ss', str(start), '-i', str(video), '-t', str(dur),
        '-vn', '-ac', '1', '-ar', '16000', '-c:a', 'flac', str(dst),
    ], check=True)


def call_groq(client, path, language):
    kw = dict(
        file=(path.name, path.read_bytes()),
        model=MODEL,
        response_format='verbose_json',
        timestamp_granularities=['word', 'segment'],
        temperature=0.0,
        prompt=PROMPT,
    )
    if language:
        kw['language'] = language
    r = client.audio.transcriptions.create(**kw)
    return r.model_dump() if hasattr(r, 'model_dump') else dict(r)


def transcribe_groq(video, total, language=None):
    from groq import Groq
    client = Groq()
    words, segments, text = [], [], []
    with tempfile.TemporaryDirectory() as tmp:
        t = 0.0
        while t < total - 0.05:
            dur = min(CHUNK, total - t)
            a = Path(tmp) / f'chunk{int(t)}.flac'
            audio(video, a, t, dur)
            r = call_groq(client, a, language)
            for w in r.get('words') or []:
                words.append(dict(word=w['word'], start=round(w['start'] + t, 3), end=round(w['end'] + t, 3)))
            for s in r.get('segments') or []:
                segments.append(dict(start=round(s['start'] + t, 3), end=round(s['end'] + t, 3), text=s['text']))
            text.append(r.get('text', ''))
            t += dur
    return dict(text=' '.join(x.strip() for x in text), segments=segments, words=words, duration=total, model=MODEL)


def transcribe_local(video, total):
    # 1. Try local Parakeet ONNX (kit/words.py)
    if glob.glob(str(KIT / 'models' / 'sherpa-onnx-nemo-parakeet*')):
        sys.path.insert(0, str(KIT))
        import words as local_words
        raw = local_words.recognise(local_words.load(str(video)))
        ws = []
        for i, (w_txt, st) in enumerate(raw):
            en = raw[i + 1][1] if i + 1 < len(raw) else min(total, st + 0.35)
            ws.append(dict(word=w_txt, start=round(st, 3), end=round(max(st + 0.05, en), 3)))
        full_text = ' '.join(w['word'] for w in ws)
        segs = [dict(start=ws[0]['start'], end=ws[-1]['end'], text=full_text)] if ws else []
        return dict(text=full_text, segments=segs, words=ws, duration=total, model='parakeet-local')

    # 2. Try faster-whisper if installed
    try:
        from faster_whisper import WhisperModel
        model = WhisperModel('base', device='cpu', compute_type='int8')
        seg_iter, _ = model.transcribe(str(video), word_timestamps=True)
        ws, segs, texts = [], [], []
        for s in seg_iter:
            segs.append(dict(start=round(s.start, 3), end=round(s.end, 3), text=s.text))
            texts.append(s.text.strip())
            for w in getattr(s, 'words', []) or []:
                ws.append(dict(word=w.word.strip(), start=round(w.start, 3), end=round(w.end, 3)))
        return dict(text=' '.join(texts), segments=segs, words=ws, duration=total, model='faster-whisper-base')
    except ImportError:
        pass

    sys.exit(
        'No transcription backend available. Either:\n'
        '  1. Set GROQ_API_KEY (free at https://console.groq.com/keys), OR\n'
        '  2. Run setup with local voice/word-timing models: kit/setup.ps1 -Voice (Windows) or ./install.sh --voice (macOS/Linux).'
    )


def transcribe(video, out=None, language=None):
    video = Path(video).resolve()
    out = Path(out) if out else video.with_name(video.stem + '.transcript.json')
    total = duration(video)
    if os.environ.get('GROQ_API_KEY'):
        data = transcribe_groq(video, total, language)
    else:
        data = transcribe_local(video, total)
    out.write_text(json.dumps(data, indent=1, ensure_ascii=False), encoding='utf-8')
    return out


if __name__ == '__main__':
    ap = argparse.ArgumentParser()
    ap.add_argument('video')
    ap.add_argument('--out')
    ap.add_argument('--language')
    a = ap.parse_args()
    p = transcribe(a.video, a.out, a.language)
    d = json.loads(p.read_text(encoding='utf-8'))
    print(f'wrote {p}  ({len(d["words"])} words, model={d.get("model")})')
    for s in d['segments']:
        print(f'{s["start"]:7.2f}-{s["end"]:7.2f}  {s["text"].strip()}')
