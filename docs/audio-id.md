# Audio identification

The edit uses the reference's own sound by default: the same music track, from the same section, and the same sound effects. The user changes that by naming or linking another track.

## Pipeline

1. Facts. yt-dlp lists `track` and `artist` for many reels. A placeholder such as "Original audio" is not a candidate.
2. Optional fingerprint. With `CUTCRAFT_ACOUSTID_KEY` set and `fpcalc` installed, a Chromaprint fingerprint of the reel is looked up at AcoustID. This sends a hash of the reel's audio to a third party, so it is off unless the user supplies a key. Nothing is sent otherwise.
3. Full track. yt-dlp searches for `<artist> - <title> audio` (title and artist only) and tries the first three results.
4. Alignment. A download is accepted only when `audio_id/align.py` finds the reel inside it with score >= 0.30, z-score >= 6 and a margin of at least 0.06 over the best other section. Otherwise the next result is tried, and then the next candidate.
5. Effects. The aligned music is cut from the track and subtracted from the reel. What remains is the sound effects. Each is matched to `assets/sfx/library.json`. An effect with no match is cut out of the music-free audio and kept as a clip.
6. Plan. `AudioPlan::build` returns the music (track, start, rate, pitch change, level) and the effects (file, start, level, origin).

When nothing matches, the reel's own audio is the soundtrack and no effects are added on top.

## Alignment method

Both signals become centred chroma sequences (10.8 frames per second). The reel's chroma is resampled for each playback rate from 0.75 to 1.35 (1.25 percent steps) and slid over the track by FFT cross-correlation summed over the 12 pitch classes. Two pitch hypotheses are tried per rate: the reel was resampled (pitch moved with the tempo) or only the tempo changed. The best hit is refined on the onset envelope at 43 frames per second with parabolic interpolation, and then on the waveform to the sample when the reel's pitch followed its tempo or the speed is unchanged.

## Effect detection method

The reel and the music are compared on a mel spectrogram (40 bands plus one sub-bass band). The music gain per band is the 30th percentile of reel/music, since effects only add energy. The residual is `max(reel - 1.35 * gain * music, 0)`. Regions where the residual stays above a noise floor (hysteresis, merge gap 0.15 s) are events.

When the music's audio can be placed on the reel's sample grid, the music is also subtracted in the time domain, which gives the effects as audio. Library files are then located by normalised cross-correlation, which gives the start to the sample and the level in dB.

Matching slides each library file's mel patch (five time scales) over the residual. The patch is padded with silence to the region length, so a short punch cannot match one onset inside a long whoosh. The three closest files are always reported.

## Measured on synthetic material

Two synthetic songs (chords, melody, drums), six effects (whoosh up, whoosh down, sub boom, riser, punch, glitch), 15 s reel at 0.8x level.

| Check | Result |
|---|---|
| Section start | 23.402 s for a true 23.400 s |
| Reel played 1.1x faster | found at 29.984 s for a true 30.000 s, rate 1.102, pitch +1.69 semitones |
| Wrong track | rejected (score 0.22, z 3.4) |
| Six effects named | 6 of 6 |
| Effect start, clean | within 4 ms |
| Effect start, 96 kbps AAC | within 15 ms |
| Effect level | within 0.5 dB clean, within 1 dB lossy |
| Music only | no effects reported |

`backend/scripts/tests/test_audio_id.py` runs these.

## Limits

- A tempo change that keeps the pitch cannot be rebuilt sample by sample, so the music is subtracted in the mel domain only. Effects are found and matched, but not cut out as audio.
- A reel with a voiceover shows the voice as an effect. Speech is not separated yet.
- Without a matching track the effect list may include drum hits. It is labelled low confidence and only clear library matches are used.
- The synthetic test material has cleaner separation than commercial recordings. The thresholds were set on it and need checking on real reels.
