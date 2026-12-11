#!/usr/bin/env python3
"""pro-video-edit: edit a raw video like a pro editor (silence cuts, punch/smooth/ken-burns zooms,
kinetic text animations, word-synced captions, image/B-roll overlays, and music).

    python skills/pro-video-edit/build.py spec.json
"""
import html
import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'kit'))
from reel import Comp, Job, bare, finish, karaoke, rich, word_caps  # noqa: E402

FULL = 'position:absolute;left:0;top:0;width:1080px;height:1920px'


def trim_silence_clip(src: Path, dst: Path, noise_db: float = -32.0, min_silence: float = 0.45, pad: float = 0.08) -> Path:
    """Detect silent pauses with ffmpeg silencedetect and jump-cut them out cleanly."""
    if dst.exists() and dst.stat().st_mtime >= src.stat().st_mtime:
        return dst
    dur_out = subprocess.check_output(
        ['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'default=nw=1:nk=1', str(src)],
        text=True,
    ).strip()
    total = float(dur_out)
    p = subprocess.run(
        ['ffmpeg', '-hide_banner', '-i', str(src), '-af', f'silencedetect=noise={noise_db}dB:d={min_silence}', '-f', 'null', '-'],
        capture_output=True, text=True,
    )
    starts = [float(m.group(1)) for m in re.finditer(r'silence_start:\s*([0-9.]+)', p.stderr)]
    ends = [float(m.group(1)) for m in re.finditer(r'silence_end:\s*([0-9.]+)', p.stderr)]
    if not starts:
        return src
    if len(ends) < len(starts):
        ends.append(total)

    keep = []
    cur = 0.0
    for s_t, e_t in zip(starts, ends):
        seg_end = min(total, s_t + pad)
        if seg_end - cur >= 0.25:
            keep.append((cur, seg_end))
        cur = max(0.0, e_t - pad)
    if total - cur >= 0.25:
        keep.append((cur, total))

    if not keep or (len(keep) == 1 and keep[0][0] <= 0.05 and keep[0][1] >= total - 0.05):
        return src

    v_parts, a_parts, labels = [], [], []
    for i, (ks, ke) in enumerate(keep):
        v_parts.append(f'[0:v]trim=start={ks:.3f}:end={ke:.3f},setpts=PTS-STARTPTS[v{i}]')
        a_parts.append(f'[0:a]atrim=start={ks:.3f}:end={ke:.3f},asetpts=PTS-STARTPTS[a{i}]')
        labels.append(f'[v{i}][a{i}]')
    flt = ';'.join(v_parts + a_parts) + f';{"".join(labels)}concat=n={len(keep)}:v=1:a=1[v][a]'
    subprocess.run(
        ['ffmpeg', '-y', '-v', 'error', '-i', str(src), '-filter_complex', flt,
         '-map', '[v]', '-map', '[a]', '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '18',
         '-c:a', 'aac', '-b:a', '192k', str(dst)],
        check=True,
    )
    return dst


def add_zooms(c: Comp, j: Job, s: dict):
    origin = s.get('zoom_origin', [540, 780])
    c.css.append(f'#vw{{left:0;top:0;width:1080px;height:1920px;transform-origin:{origin[0]}px {origin[1]}px}}')
    zooms = s.get('zooms', [])
    if not zooms:
        # Subtle default life so static talking heads never feel dead
        c.js.append(f'tl.fromTo("#vw",{{scale:1.0}},{{scale:1.05,duration:{c.dur:.3f},ease:"none"}},0);')
        return

    c.js.append('tl.set("#vw",{scale:1.0,x:0,y:0},0);')
    events = sorted(zooms, key=lambda z: j.t(z.get('at', 0)))
    for z in events:
        t0 = max(0.0, j.t(z.get('at', 0)))
        dur = float(z.get('dur', 1.4))
        scale = float(z.get('scale', 1.24))
        style = z.get('style', 'punch')
        t_end = min(c.dur - 0.05, t0 + dur)
        if t0 >= c.dur - 0.15:
            continue

        if style == 'punch':
            c.js.append(f'tl.set("#vw",{{scale:{scale}}}, {t0:.3f});')
            if z.get('reset', True):
                c.js.append(f'tl.set("#vw",{{scale:1.0}}, {t_end:.3f});')
        elif style == 'smooth':
            in_d = min(0.35, dur * 0.35)
            out_d = min(0.35, dur * 0.35)
            c.js.append(f'tl.to("#vw",{{scale:{scale},duration:{in_d:.3f},ease:"power2.out"}},{t0:.3f});')
            if z.get('reset', True) and t_end > t0 + in_d:
                c.js.append(f'tl.to("#vw",{{scale:1.0,duration:{out_d:.3f},ease:"power2.inOut"}},{max(t0 + in_d, t_end - out_d):.3f});')
        elif style == 'ken_burns':
            dx = float(z.get('dx', 0))
            dy = float(z.get('dy', -20))
            c.js.append(f'tl.to("#vw",{{scale:{scale},x:{dx},y:{dy},duration:{max(0.2, t_end - t0):.3f},ease:"none"}},{t0:.3f});')
        elif style == 'shake':
            c.js.append(
                f'tl.to("#vw",{{scale:{scale},x:-10,y:8,duration:0.06,ease:"power2.out"}},{t0:.3f});'
                f'tl.to("#vw",{{x:10,y:-6,duration:0.06}},{t0+0.06:.3f});'
                f'tl.to("#vw",{{x:-6,y:4,duration:0.06}},{t0+0.12:.3f});'
                f'tl.to("#vw",{{scale:1.0,x:0,y:0,duration:0.18,ease:"power2.out"}},{t0+0.18:.3f});'
            )


def add_texts(c: Comp, j: Job, s: dict):
    c.css.append('''
.kt{position:absolute;left:70px;width:940px;text-align:center;visibility:hidden;z-index:20}
.kt-slam{font:900 84px/1.02 'Archivo Black','Inter',sans-serif;text-transform:uppercase;letter-spacing:-.02em;
  -webkit-text-stroke:6px #000;paint-order:stroke fill;text-shadow:0 10px 24px rgba(0,0,0,.55)}
.kt-slide{font:800 64px/1.1 'Inter',sans-serif;letter-spacing:-.02em;text-shadow:0 6px 20px rgba(0,0,0,.65)}
.kt-pop{display:inline-block;padding:18px 34px;border-radius:22px;font:800 54px/1.1 'Inter',sans-serif;
  box-shadow:0 16px 40px rgba(0,0,0,.45)}
.kt-stat{font:900 120px/1 'Archivo Black','Inter',sans-serif;letter-spacing:-.03em;
  -webkit-text-stroke:6px #000;paint-order:stroke fill;text-shadow:0 10px 26px rgba(0,0,0,.55)}
''')
    for idx, item in enumerate(s.get('texts', [])):
        t0 = max(0.0, j.t(item.get('at', 0)))
        dur = float(item.get('dur', 2.0))
        t1 = min(c.dur, t0 + dur)
        if t0 >= c.dur - 0.1:
            continue
        style = item.get('style', 'slam')
        top = int(item.get('top', 320))
        color = item.get('color', '#FFE14D' if style == 'slam' else '#FFFFFF')
        bg = item.get('bg', '#111111')
        eid = f'kt{idx}'
        raw_txt = str(item.get('text', ''))

        if style == 'pop':
            c.body.append(
                f'<div id="{eid}" class="kt" style="top:{top}px">'
                f'<span class="kt-pop" style="color:{color};background:{bg}">{rich(raw_txt)}</span></div>'
            )
            c.js.append(
                f'tl.fromTo("#{eid}",{{scale:0.6,y:24,autoAlpha:0}},{{scale:1,y:0,autoAlpha:1,duration:0.24,ease:"back.out(2)"}},{t0:.3f});'
                f'tl.to("#{eid}",{{scale:0.88,autoAlpha:0,duration:0.18,ease:"power2.in"}},{max(t0+0.25, t1-0.18):.3f});'
            )
        elif style == 'slide_up':
            c.body.append(f'<div id="{eid}" class="kt kt-slide" style="top:{top}px;color:{color}">{rich(raw_txt)}</div>')
            c.js.append(
                f'tl.fromTo("#{eid}",{{y:48,autoAlpha:0}},{{y:0,autoAlpha:1,duration:0.28,ease:"power3.out"}},{t0:.3f});'
                f'tl.to("#{eid}",{{y:-24,autoAlpha:0,duration:0.2,ease:"power2.in"}},{max(t0+0.3, t1-0.2):.3f});'
            )
        elif style == 'typewriter':
            c.body.append(f'<div id="{eid}" class="kt kt-slide" style="top:{top}px;color:{color}"></div>')
            safe_js = json.dumps(raw_txt)
            type_d = min(1.0, max(0.3, dur * 0.55))
            c.js.append(
                f'tl.set("#{eid}",{{autoAlpha:1}},{t0:.3f});'
                f'tl.to({{n:0}},{{n:{len(raw_txt)},duration:{type_d:.3f},ease:"none",onUpdate:function(){{document.getElementById("{eid}").textContent={safe_js}.slice(0,Math.round(this.targets()[0].n));}}}},{t0:.3f});'
                f'tl.to("#{eid}",{{autoAlpha:0,duration:0.18}},{max(t0+type_d, t1-0.18):.3f});'
            )
        elif style == 'stat':
            target_val = float(item.get('to', 100))
            suffix = html.escape(str(item.get('suffix', '')))
            prefix = html.escape(str(item.get('prefix', '')))
            c.body.append(
                f'<div id="{eid}" class="kt kt-stat" style="top:{top}px;color:{color}">{prefix}0{suffix}</div>'
            )
            c.js.append(
                f'tl.fromTo("#{eid}",{{scale:0.75,autoAlpha:0}},{{scale:1,autoAlpha:1,duration:0.25,ease:"back.out(1.8)"}},{t0:.3f});'
                f'tl.to({{v:0}},{{v:{target_val},duration:{min(1.2, dur*0.6):.3f},ease:"power2.out",onUpdate:function(){{document.getElementById("{eid}").textContent={json.dumps(prefix)}+Math.round(this.targets()[0].v)+{json.dumps(suffix)};}}}},{t0:.3f});'
                f'tl.to("#{eid}",{{autoAlpha:0,duration:0.18}},{max(t0+0.3, t1-0.18):.3f});'
            )
        else:  # slam
            c.body.append(f'<div id="{eid}" class="kt kt-slam" style="top:{top}px;color:{color}">{rich(raw_txt)}</div>')
            c.js.append(
                f'tl.fromTo("#{eid}",{{scale:1.55,autoAlpha:0}},{{scale:1,autoAlpha:1,duration:0.22,ease:"back.out(2.2)"}},{t0:.3f});'
                f'tl.to("#{eid}",{{scale:0.9,autoAlpha:0,duration:0.16,ease:"power2.in"}},{max(t0+0.25, t1-0.16):.3f});'
            )


def add_overlays(c: Comp, j: Job, s: dict):
    c.css.append('.ov{position:absolute;visibility:hidden;border-radius:24px;box-shadow:0 20px 50px rgba(0,0,0,.55);object-fit:cover;z-index:15}')
    for idx, ov in enumerate(s.get('overlays', [])):
        imgs = j.images(ov.get('image'))
        if not imgs:
            continue
        t0 = max(0.0, j.t(ov.get('at', 0)))
        dur = float(ov.get('dur', 2.2))
        t1 = min(c.dur, t0 + dur)
        if t0 >= c.dur - 0.1:
            continue
        anim = ov.get('anim', 'pop')
        w = int(ov.get('width', 760 if anim != 'fullscreen' else 1080))
        left = int(ov.get('left', (1080 - w) // 2))
        top = int(ov.get('top', 280 if anim != 'fullscreen' else 0))
        oid = f'ov{idx}'
        extra = 'height:1920px;border-radius:0;' if anim == 'fullscreen' else ''
        c.body.append(f'<img id="{oid}" class="ov" src="{c.asset(imgs[0])}" style="left:{left}px;top:{top}px;width:{w}px;{extra}">')
        if anim == 'slide_left':
            c.js.append(
                f'tl.fromTo("#{oid}",{{x:340,autoAlpha:0}},{{x:0,autoAlpha:1,duration:0.28,ease:"power3.out"}},{t0:.3f});'
                f'tl.to("#{oid}",{{x:-340,autoAlpha:0,duration:0.22,ease:"power2.in"}},{max(t0+0.3, t1-0.22):.3f});'
            )
        elif anim == 'slide_right':
            c.js.append(
                f'tl.fromTo("#{oid}",{{x:-340,autoAlpha:0}},{{x:0,autoAlpha:1,duration:0.28,ease:"power3.out"}},{t0:.3f});'
                f'tl.to("#{oid}",{{x:340,autoAlpha:0,duration:0.22,ease:"power2.in"}},{max(t0+0.3, t1-0.22):.3f});'
            )
        else:
            c.js.append(
                f'tl.fromTo("#{oid}",{{scale:0.75,autoAlpha:0}},{{scale:1,autoAlpha:1,duration:0.24,ease:"back.out(1.7)"}},{t0:.3f});'
                f'tl.to("#{oid}",{{scale:0.85,autoAlpha:0,duration:0.18,ease:"power2.in"}},{max(t0+0.25, t1-0.18):.3f});'
            )


def add_captions(c: Comp, j: Job, s: dict):
    style = s.get('captions', 'bold_yellow')
    top = int(s.get('caption_top', 1320))
    keys = s.get('keys', [])
    if style == 'none':
        return
    if style == 'karaoke':
        karaoke(c, j.words, top, 'kc')
    elif style == 'tiktok_pop':
        c.css.append(f'''
.tp{{position:absolute;left:60px;width:960px;top:{top}px;text-align:center;visibility:hidden;z-index:25;
  font:800 68px/1.08 'TikTok Sans','Inter',sans-serif;color:#fff;-webkit-text-stroke:5px #000;paint-order:stroke fill;
  text-shadow:0 6px 18px rgba(0,0,0,.6)}}
.tp .k{{color:#FFE14D}}
''')
        word_caps(c, j.words, 'tp', '', maxw=3, maxc=20, keys=keys, pop=(1.16, 0.10))
    elif style == 'minimal':
        c.css.append(f'''
.mn{{position:absolute;left:90px;width:900px;top:{top+60}px;text-align:center;visibility:hidden;z-index:25;
  font:600 44px/1.2 'Inter',sans-serif;color:#fff;text-shadow:0 3px 12px rgba(0,0,0,.85)}}
.mn .k{{color:#FFE14D}}
''')
        word_caps(c, j.words, 'mn', '', maxw=4, maxc=26, keys=keys)
    else:  # bold_yellow
        c.css.append(f'''
.by{{position:absolute;left:60px;width:960px;top:{top}px;text-align:center;visibility:hidden;z-index:25;
  font:900 84px/1.02 'Archivo Black','Inter',sans-serif;color:#fff;text-transform:uppercase;letter-spacing:-.01em;
  -webkit-text-stroke:6px #000;paint-order:stroke fill;text-shadow:0 8px 0 rgba(0,0,0,.5)}}
.by .k{{color:#FFE14D}}
''')
        word_caps(c, j.words, 'by', '', maxw=2, maxc=18, keys=keys, pop=(1.22, 0.11))


def mix_music(out_mp4: Path, music_path: Path, vol: float = 0.14):
    tmp = out_mp4.with_suffix('.tmp.mp4')
    subprocess.run(
        ['ffmpeg', '-y', '-v', 'error', '-i', str(out_mp4), '-stream_loop', '-1', '-i', str(music_path),
         '-filter_complex', f'[1:a]volume={vol}[m];[0:a][m]amix=inputs=2:duration=first:dropout_transition=2[a]',
         '-map', '0:v', '-map', '[a]', '-c:v', 'copy', '-c:a', 'aac', '-b:a', '192k', str(tmp)],
        check=True,
    )
    tmp.replace(out_mp4)


def main():
    if len(sys.argv) < 2:
        sys.exit('usage: python build.py <spec.json>')
    spec_file = Path(sys.argv[1]).resolve()
    raw_spec = json.loads(spec_file.read_text(encoding='utf-8'))

    if raw_spec.get('trim_silence'):
        v_path = Path(raw_spec['video'])
        if not v_path.is_absolute():
            v_path = (spec_file.parent / v_path).resolve()
        trimmed = v_path.with_name(f'.{v_path.stem}.trimmed.mp4')
        used = trim_silence_clip(
            v_path, trimmed,
            noise_db=float(raw_spec.get('silence_db', -32.0)),
            min_silence=float(raw_spec.get('min_silence', 0.45)),
        )
        if used != v_path:
            raw_spec['video'] = str(used)
            patched = spec_file.with_name(f'.{spec_file.stem}.trimmed.json')
            patched.write_text(json.dumps(raw_spec, indent=2), encoding='utf-8')
            spec_file = patched

    j = Job(spec_file, 'pro-edit')
    c = Comp(j, 'pro-edit')
    c.body.append('<div id="vw" class="a">' + c.video(j.clip, FULL, 'bg') + '</div>')

    add_zooms(c, j, j.s)
    add_overlays(c, j, j.s)
    add_texts(c, j, j.s)
    add_captions(c, j, j.s)

    finish(j, c, safe_top=1400)

    if j.s.get('music'):
        m_path = j.path(j.s['music'])
        if m_path.exists():
            mix_music(j.out, m_path, float(j.s.get('music_vol', 0.14)))
            print(f'mixed background music: {m_path.name}')


if __name__ == '__main__':
    main()
