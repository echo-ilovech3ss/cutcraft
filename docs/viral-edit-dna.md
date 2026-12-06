# CutCraft Viral Edit DNA — Quantitative 9:16 YouTube Shorts Benchmark

> **Dataset:** 16 strictly verified, true-vertical **9:16 (`height > width`)**, short-form (**9.9s–41.1s**), high-view (**190K–25.8M**, **73.25M combined views**) YouTube Shorts across 4 core genres.
> **Pipeline:** `yt-dlp` hashtag `/shorts` harvest → `ffprobe` strict 9:16 + duration verification → `librosa` BPM/sub-bass beat-drop detection → `OpenCV` frame-by-frame cut, flash (`Δluma > +40`), brightness/contrast, letterbox/vignette, and optical-motion analysis → direct 4-panel keyframe visual inspection.
> **Structured JSON:** [`docs/viral-edit-dna.json`](./viral-edit-dna.json)

---

## Top 4 Verified 9:16 Benchmark URLs (One Per Genre)

| Genre | Title | Verified 9:16 URL | Views | Spec | Key DNA Highlight |
| :--- | :--- | :--- | ---: | :--- | :--- |
| **Movie / TV Show** | Hal Jordan’s Crazy Test Nearly Got John Stewart Killed (*HBO Lanterns*) | https://www.youtube.com/shorts/dxhEtqA9QbU | 484K | `1080x1920` · `60fps` · `18.2s` | 22% cinema bars, top gradient hook bar, hard white flash synced to `5.34s` cliff drop |
| **Horror Edit** | Leatherface Edit \| The Texas Chainsaw Massacre 1974 | https://www.youtube.com/shorts/w0n-F09EptU | 1.49M | `720x1280` · `30fps` · `10.5s` | `172.3 BPM`, ASL collapses `3.92x` (`2.55s → 0.65s`), **5 white flashes**, luma `29.9`, motion `2.47x` |
| **Dark Psychology / Stoicism** | Stay Silent and Become Dangerous (`#darkpsychology`) | https://www.youtube.com/shorts/B1bG2-_UwEM | 1.87M | `1080x1920` · `30fps` · `17.9s` | Jet-black 9:16 canvas, centered vignetted 4:3 frame, **WHITE + RED** top hook & kinetic captions, 6 flashes |
| **Velocity / Speed-Ramp** | He Was Never Human (*Terminator 2* 60fps Phonk Velocity) | https://www.youtube.com/shorts/DgVPYmI9omA | 22.69M | `1080x1920` · `60fps` · `21.6s` | 60fps optical-flow slow-mo → `3.95s` bass drop → ASL `2.90x` faster (`3.95s → 1.36s`), whip-blur transitions |

---

## Cross-Genre Quantitative DNA Matrix (Medians)

| Metric | Movie / TV (`n=4`) | Horror (`n=4`) | Dark Psychology (`n=4`) | Velocity / Speed-Ramp (`n=4`) |
| :--- | :---: | :---: | :---: | :---: |
| **Combined Views** | 6.88M | 7.54M | 28.07M | 30.76M |
| **Duration (s)** | `25.9s` (`18.2–33.1`) | `16.7s` (`10.5–41.1`) | `26.3s` (`17.9–40.3`) | `17.8s` (`9.9–33.4`) |
| **60fps Share** | `50%` | `50%` | `25%` | `50%` |
| **BPM** | `117.7` (`103–136`) | `117.5` (`112–172`) | `112.6` (`103–129`) | **`126.1`** (`103–172`) |
| **Beat-Drop Position** | `38.1%` | `47.9%` | `33.4%` | **`67.8%`** |
| **Drop Energy / Sub-Bass Ratio** | `1.18x` / `1.46x` | **`2.71x`** / `4.21x` | `1.05x` / `1.60x` | `2.15x` / **`9.15x`** |
| **Cuts / Video (Cuts/s)** | `15.5` (`0.63/s`) | `12.5` (`0.83/s`) | `16.0` (`0.53/s`) | `13.0` (`0.64/s`) |
| **ASL Pre-Drop → Post-Drop** | `1.50s → 1.38s` | **`2.12s → 0.82s`** | `1.58s → 1.66s` | `2.00s → 1.27s` |
| **Pacing Acceleration (`Pre/Post`)** | `1.07x` | **`1.61x`** (peak `3.92x`) | `0.83x` (steady) | `1.16x` (peak `2.90x`) |
| **Beat / Onset Sync (±100ms)** | **`48.1%`** / `53.1%` | `44.0%` / `34.1%` | `43.6%` / **`73.9%`** | `27.4%` / `56.3%` |
| **Flash Spikes (`Δluma > +40`)** | `2.0` (max `4`) | `1.0` (max `5`) | **`4.0`** (max `12`) | `1.0` (max `2`) |
| **Black-Frame Dips** | `0.0` | `0.0` | **`4.0`** | `0.0` |
| **Brightness Luma (0–255)** | `74.1` (*moody_dim*) | **`33.4`** (*deep dark*) | `54.9` (*dark*) | `66.3` (*dark/moody*) |
| **Contrast Std / Saturation** | **`65.9`** / `64.8` | `42.6` / `51.5` | `62.7` / `89.7` | `59.4` / `64.7` |
| **Letterbox / Black Surround %** | Varies (bars or blur-fill) | **`94.5%`** | **`92.7%`** | `70.0%` |
| **Motion Surge (`Post/Pre`)** | `1.06x` | `1.23x` (peak `2.47x`) | `1.61x` (peak `2.39x`) | **`1.70x`** (peak `2.20x`) |

---

## Genre-by-Genre Breakdown & Verified 16-Video Dataset

### 1. Movie / TV Show Edits (`movie_tv_edit`)
**Signature DNA:** Theatrical contrast (`std 65.9`), crisp beat-locked cuts (`48.1%` beat sync), 2–4 hard exposure flashes on dramatic turns, and heavy vertical motion-blur whip transitions bridging character reveals.

| ID / URL | Title | Views | Res · FPS · Dur | BPM · Drop | Cuts · ASL (Pre→Post) | Flashes | Luma | Motion (Pre→Post) |
| :--- | :--- | ---: | :--- | :--- | :--- | :---: | :---: | :---: |
| [dxhEtqA9QbU](https://www.youtube.com/shorts/dxhEtqA9QbU) | Hal Jordan’s Crazy Test (*HBO Lanterns*) | 484K | `1080x1920` · `60` · `18.2s` | `112.3` · `5.34s` | `13` · `1.07s → 1.28s` | 2 | `76.3` | `2.12 → 2.56` |
| [Bmn_Qm1OR_s](https://www.youtube.com/shorts/Bmn_Qm1OR_s) | Actors In Their Most Iconic Roles (*Peaky Blinders/Oppenheimer*) | 3.38M | `1080x1920` · `60` · `24.8s` | `136.0` · `2.69s` | `10` · `2.69s → 2.00s` | 4 | `61.6` | `5.02 → 5.92` |
| [2a1j-7atvXM](https://www.youtube.com/shorts/2a1j-7atvXM) | HORUS vs SET FIGHT (*Gods of Egypt*) | 1.86M | `1080x1920` · `30` · `33.1s` | `123.0` · `15.46s` | `18` · `1.93s → 1.47s` | 2 | `71.9` | `10.02 → 6.28` |
| [FFTmKhdt--U](https://www.youtube.com/shorts/FFTmKhdt--U) | One Attack Changes Everything (*Wonder Woman*) | 1.15M | `720x1280` · `30` · `27.0s` | `103.4` · `15.53s` | `32` · `0.71s → 0.94s` | 2 | `130.9` | `10.29 → 9.76` |

**Observed Human Tricks:**
- **Cinema framing in 9:16:** Either pure black 20–22% top/bottom letterbox bars (`dxhEtqA9QbU`, `2a1j-7atvXM`) or mirrored blurred-zoom vertical fill (`FFTmKhdt--U`).
- **Top-edge hook text:** Placing a single-line hook right above the upper letterbox line (`"He had seconds to survive"`) retains retention without obscuring actors' faces.
- **Vertical whip-blur + flash-cut:** `Bmn_Qm1OR_s` uses a 3–5 frame vertical directional motion-blur whip (`t=8.1s`) paired with exposure spikes to transform actors into iconic dark-graded roles.

---

### 2. Horror Edits (`horror_edit`)
**Signature DNA:** Lowest brightness (`luma 33.4`), near-universal heavy black cinema bars (`94.5%`), steepest pacing collapse after the beat drop (`2.12s → 0.82s` median ASL; up to `3.92x` acceleration), and massive bass drops (`4.21x`).

| ID / URL | Title | Views | Res · FPS · Dur | BPM · Drop | Cuts · ASL (Pre→Post) | Flashes | Luma | Motion (Pre→Post) |
| :--- | :--- | ---: | :--- | :--- | :--- | :---: | :---: | :---: |
| [w0n-F09EptU](https://www.youtube.com/shorts/w0n-F09EptU) | Leatherface Edit (*Texas Chainsaw Massacre 1974*) | 1.49M | `720x1280` · `30` · `10.5s` | `172.3` · `2.55s` | `11` · `2.55s → 0.65s` | 5 | `29.9` | `2.19 → 5.41` |
| [YWwTRA6TISA](https://www.youtube.com/shorts/YWwTRA6TISA) | The Conjuring 2013 Aesthetic Edit | 432K | `1080x1920` · `60` · `12.1s` | `117.5` · `1.49s` | `21` · `0.50s → 0.53s` | 1 | `31.4` | `1.65 → 2.34` |
| [gz2iMPTaE7w](https://www.youtube.com/shorts/gz2iMPTaE7w) | Pennywise Is watching us (*IT*) | 5.08M | `720x1280` · `60` · `21.3s` | `112.3` · `15.23s` | `13` · `1.69s → 1.00s` | 0 | `58.0` | `4.32 → 4.38` |
| [0vW9n2XuaoE](https://www.youtube.com/shorts/0vW9n2XuaoE) | Most Scary scene in horror movie history (*Conjuring*) | 538K | `1080x1920` · `25` · `41.1s` | `117.5` · `32.53s` | `12` · `3.25s → 2.13s` | 1 | `35.4` | `2.96 → 3.07` |

**Observed Human Tricks:**
- **Tension-then-shatter pacing:** Hold 1–2 long eerie shots (`2.5s–3.25s`) before the drop, then shatter into `0.53s–0.65s` flash-strobed impact cuts (`w0n-F09EptU`, `YWwTRA6TISA`).
- **Crushed shadows & desaturated cold LUT:** Luma stays tightly pinned in `29–36` with desaturated teal/rust or cold grey-green shadows.
- **Clutter-free center:** Zero dialogue subtitles; either completely textless (`w0n-F09EptU`, `YWwTRA6TISA`) or a single top-bar emoji anchor + drop-synced skull pulse (`gz2iMPTaE7w`).

---

### 3. Dark Psychology / Stoicism / Deep Quotes (`dark_psychology`)
**Signature DNA:** Highest onset sync (`73.9%`), ONLY genre with heavy **black-frame dips** (`4.0` median) and frequent subtle exposure pulses (`4–12` flashes), steady readable ASL (`1.58s–1.66s`), and a remarkably standardized faceless visual template.

| ID / URL | Title | Views | Res · FPS · Dur | BPM · Drop | Cuts · ASL (Pre→Post) | Flashes / Black Dips | Luma | Motion (Pre→Post) |
| :--- | :--- | ---: | :--- | :--- | :--- | :---: | :---: | :---: |
| [B1bG2-_UwEM](https://www.youtube.com/shorts/B1bG2-_UwEM) | Stay Silent and Become Dangerous (`#darkpsychology`) | 1.87M | `1080x1920` · `30` · `17.9s` | `117.5` · `9.80s` | `17` · `0.75s → 1.34s` | `6` / `4` | `43.5` | `3.70 → 2.36` |
| [eFY3uxP-nj4](https://www.youtube.com/shorts/eFY3uxP-nj4) | Goggins Mindset \| Stay Hard (`#stoicism`) | 25.80M | `1080x1920` · `60` · `22.9s` | `107.7` · `2.55s` | `10` · `2.55s → 1.84s` | `1` / `0` | `62.2` | `1.50 → 3.58` |
| [YB838EIb2Dk](https://www.youtube.com/shorts/YB838EIb2Dk) | Why Marcus Aurelius Thought About Death (`#stoicism`) | 190K | `1080x1920` · `30` · `29.7s` | `129.2` · `14.93s` | `18` · `1.49s → 1.47s` | `12` / `4` | `58.0` | `4.24 → 4.06` |
| [Fcctzrr2-7s](https://www.youtube.com/shorts/Fcctzrr2-7s) | The Power of Struggle (`#darkpsychology`) | 214K | `720x1280` · `30` · `40.3s` | `103.4` · `6.69s` | `15` · `1.67s → 2.58s` | `2` / `4` | `51.8` | `2.03 → 4.61` |

**Observed Human Tricks:**
- **The Faceless Dark-Psych Template (3 of 4 viral hits):** Pure `#000000` 9:16 canvas → centered square/4:3 rounded-corner heavily vignetted dark B-roll/AI imagery → persistent top serif title splitting **WHITE + BLOOD-RED** power word (`"STAY SILENT"`, `"Memento Mori"`, `"The Power of Struggle"`) → lower-third italic captions with matching crimson keyword highlights.
- **Readable hypnotic cadence:** Unlike Horror/Velocity, ASL stays steady (`1.0s–1.8s`) so viewers can read every caption word while black dips and luma pulses punctuate sentences.
- **Monochrome drop shift:** `eFY3uxP-nj4` (25.8M views) snaps to stark high-contrast B&W live action right at the `2.55s` beat drop while motion jumps `2.39x`.

---

### 4. High-Energy Velocity / Speed-Ramp Edits (`velocity_speed_ramp`)
**Signature DNA:** Fastest BPM (`126.1` median, up to `172.3`), **massive sub-bass drops (`9.15x` median surge)**, biggest post-drop motion surge (`1.70x` median), and 60fps optical-flow slow-mo holds broken by hard whip-pan transitions.

| ID / URL | Title | Views | Res · FPS · Dur | BPM · Drop | Cuts · ASL (Pre→Post) | Flashes | Luma | Motion (Pre→Post) |
| :--- | :--- | ---: | :--- | :--- | :--- | :---: | :---: | :---: |
| [DgVPYmI9omA](https://www.youtube.com/shorts/DgVPYmI9omA) | He Was Never Human (*Terminator 2* Phonk Velocity) | 22.69M | `1080x1920` · `60` · `21.6s` | `103.4` · `3.95s` | `12` · `3.95s → 1.36s` | 2 | `38.6` | `1.09 → 1.99` |
| [Z2kY38a_idI](https://www.youtube.com/shorts/Z2kY38a_idI) | Coook pardon slowed (*BMW M4* Speed-Ramp) | 5.93M | `1080x1920` · `30` · `13.9s` | `129.2` · `8.01s` | `3` · `2.67s → 2.90s` | 1 | `96.6` | `5.91 → 9.23` |
| [ijNZ014-juM](https://www.youtube.com/shorts/ijNZ014-juM) | THIS BMW EDITS HITS DIFFERENT (`#speedrampedit`) | 369K | `720x1280` · `30` · `9.9s` | `123.0` · `7.69s` | `14` · `0.64s → 0.54s` | 1 | `77.3` | `8.14 → 3.29` |
| [pimLZ7NvSDw](https://www.youtube.com/shorts/pimLZ7NvSDw) | Sonic's Speed Hit Different (`#velocityedit`) | 1.77M | `1080x1920` · `60` · `33.4s` | `172.3` · `26.35s` | `24` · `1.32s → 1.17s` | 0 | `55.2` | `2.39 → 5.25` |

**Observed Human Tricks:**
- **Contrast-flip drop:** Pair a bright/organic calm intro (`Z2kY38a_idI`, `ijNZ014-juM`) with an instant cut into dark moody tunnel/matte-black hero footage (`luma 35–55`) on the bass drop.
- **60fps slow-mo → snap ramp → catch:** Hold `0.35x–0.5x` fluid 60fps slow-mo before the bass hit, burst `2.5x–4.0x` through a directional motion-blur whip (`DgVPYmI9omA` at `t=18.2s`), and snap back into slow-mo on the beat.
- **Zero caption clutter:** Center frame stays 100% clean (tiny translucent bottom watermark only) so viewers feel pure velocity and bass punch.

---

## CutCraft Engine Preset Recommendations

| Preset Key | FPS | Duration | Framing | Pre → Post Drop ASL | Flash / Transition Rules | Grade & Typography |
| :--- | :---: | :---: | :--- | :--- | :--- | :--- |
| `movie_tv_edit` | `60` | `18–32s` | 20% black cinema bars | `1.1–2.0s → 0.9–1.5s` | 2–4 white flashes (`+50` luma, 2–3f) + vertical blur whips | Moody contrast (`luma 60–85`), top-bar hook above crop line |
| `horror_edit` | `60` | `10–22s` | 20–24% black bars + heavy vignette | `1.7–3.2s → 0.55–1.0s` (`2–3.9x` accel) | 1–5 hard strobe flashes on drop cuts + impact micro-shake | Crushed dark teal/rust (`luma 28–45`), zero captions |
| `dark_psychology` | `30` | `18–35s` | `#000` canvas + rounded 4:3 vignetted window | `1.5–2.5s → 1.0–1.8s` (steady) | 3–6 black dips & luma pulses on sentence emphasis + B&W drop option | Dark vignette (`luma 42–62`), **WHITE + RED** top title & lower kinetic captions |
| `velocity_speed_ramp` | `60` | `10–22s` | Full-bleed 9:16 (POV) or 20% bars (cinema) | `2.5–4.0s → 0.55–1.35s` (`1.8–3x` accel) | `0.4x → 3.0x → 0.5x` speed-ramps + whip-blur + 1–2 beat-drop flashes | High-contrast dark/moody (`luma 38–80`), zero center text |
