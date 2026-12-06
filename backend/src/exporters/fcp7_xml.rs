use crate::models::{ClipItem, MediaAsset, MotionTransform, TimelineIR, TransitionKind};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// Adobe Premiere Pro native ticks per second (254,016,000,000).
pub const PPRO_TICKS_PER_SEC: f64 = 254_016_000_000.0;

/// Compiles a TimelineIR into an Adobe Premiere Pro compatible FCP7 XML (XMEML v4) document.
/// - Deduplicates `<file id="...">` definitions (full on first reference, empty ref after)
/// - Emits exact `pproTicksIn` / `pproTicksOut`
/// - Encodes Windows and Unix paths as `file://localhost/...`
/// - Includes multi-track video/audio, Basic Motion (`scale`, `center`, `rotation`) keyframes,
///   Opacity, Cross Dissolve transitions, and beat/shot sequence markers.
pub fn export_fcp7_xml(tl: &TimelineIR) -> String {
    let timebase = tl.fps.round().max(1.0) as u32;
    let ntsc_str = if tl.ntsc { "TRUE" } else { "FALSE" };
    let seq_frames = sec_to_frames(tl.duration_sec, tl.fps).max(1);

    let asset_map: HashMap<&str, &MediaAsset> =
        tl.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut defined_files: HashSet<String> = HashSet::new();

    let mut xml = String::with_capacity(16 * 1024);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE xmeml>\n");
    xml.push_str("<xmeml version=\"4\">\n");
    let _ = writeln!(xml, "  <sequence id=\"seq-{}\">", escape_xml(&tl.id));
    let _ = writeln!(xml, "    <name>{}</name>", escape_xml(&tl.name));
    let _ = writeln!(xml, "    <duration>{}</duration>", seq_frames);
    xml.push_str("    <rate>\n");
    let _ = writeln!(xml, "      <timebase>{}</timebase>", timebase);
    let _ = writeln!(xml, "      <ntsc>{}</ntsc>", ntsc_str);
    xml.push_str("    </rate>\n");
    xml.push_str("    <timecode>\n");
    xml.push_str("      <rate>\n");
    let _ = writeln!(xml, "        <timebase>{}</timebase>", timebase);
    let _ = writeln!(xml, "        <ntsc>{}</ntsc>", ntsc_str);
    xml.push_str("      </rate>\n");
    xml.push_str("      <string>00:00:00:00</string>\n");
    xml.push_str("      <frame>0</frame>\n");
    xml.push_str("      <displayformat>NDF</displayformat>\n");
    xml.push_str("    </timecode>\n");

    xml.push_str("    <media>\n");

    // ================= VIDEO =================
    xml.push_str("      <video>\n");
    xml.push_str("        <format>\n");
    xml.push_str("          <samplecharacteristics>\n");
    xml.push_str("            <rate>\n");
    let _ = writeln!(xml, "              <timebase>{}</timebase>", timebase);
    let _ = writeln!(xml, "              <ntsc>{}</ntsc>", ntsc_str);
    xml.push_str("            </rate>\n");
    let _ = writeln!(xml, "            <width>{}</width>", tl.width);
    let _ = writeln!(xml, "            <height>{}</height>", tl.height);
    xml.push_str("            <anamorphic>FALSE</anamorphic>\n");
    xml.push_str("            <pixelaspectratio>square</pixelaspectratio>\n");
    xml.push_str("            <fielddominance>none</fielddominance>\n");
    xml.push_str("          </samplecharacteristics>\n");
    xml.push_str("        </format>\n");

    for track in &tl.video_tracks {
        xml.push_str("        <track>\n");
        for clip in &track.clips {
            write_video_clip(
                &mut xml,
                clip,
                &asset_map,
                &mut defined_files,
                tl.fps,
                timebase,
                ntsc_str,
            );
        }
        for tr in &track.transitions {
            let start_f = sec_to_frames(tr.start_sec, tl.fps);
            let end_f = sec_to_frames(tr.end_sec, tl.fps).max(start_f + 2);
            let (t_name, effect_id) = match tr.kind {
                TransitionKind::CrossDissolve => ("Cross Dissolve", "Cross Dissolve"),
                TransitionKind::DipToBlack => ("Dip to Black", "Dip to Black"),
                TransitionKind::WhipFlash => ("Cross Dissolve", "Cross Dissolve"),
            };
            xml.push_str("          <transitionitem>\n");
            let _ = writeln!(xml, "            <start>{}</start>", start_f);
            let _ = writeln!(xml, "            <end>{}</end>", end_f);
            let _ = writeln!(
                xml,
                "            <alignment>{}</alignment>",
                escape_xml(&tr.alignment)
            );
            xml.push_str("            <rate>\n");
            let _ = writeln!(xml, "              <timebase>{}</timebase>", timebase);
            let _ = writeln!(xml, "              <ntsc>{}</ntsc>", ntsc_str);
            xml.push_str("            </rate>\n");
            xml.push_str("            <effect>\n");
            let _ = writeln!(xml, "              <name>{}</name>", t_name);
            let _ = writeln!(xml, "              <effectid>{}</effectid>", effect_id);
            xml.push_str("              <effecttype>transition</effecttype>\n");
            xml.push_str("              <mediatype>video</mediatype>\n");
            xml.push_str("            </effect>\n");
            xml.push_str("          </transitionitem>\n");
        }
        xml.push_str("          <enabled>TRUE</enabled>\n");
        xml.push_str("          <locked>FALSE</locked>\n");
        xml.push_str("        </track>\n");
    }
    xml.push_str("      </video>\n");

    // ================= AUDIO =================
    xml.push_str("      <audio>\n");
    xml.push_str("        <numOutputChannels>2</numOutputChannels>\n");
    xml.push_str("        <format>\n");
    xml.push_str("          <samplecharacteristics>\n");
    xml.push_str("            <depth>16</depth>\n");
    let _ = writeln!(xml, "            <samplerate>{}</samplerate>", tl.sample_rate);
    xml.push_str("          </samplecharacteristics>\n");
    xml.push_str("        </format>\n");

    for track in &tl.audio_tracks {
        xml.push_str("        <track>\n");
        for clip in &track.clips {
            write_audio_clip(
                &mut xml,
                clip,
                &asset_map,
                &mut defined_files,
                tl.fps,
                timebase,
                ntsc_str,
            );
        }
        xml.push_str("          <enabled>TRUE</enabled>\n");
        xml.push_str("          <locked>FALSE</locked>\n");
        xml.push_str("          <outputchannelindex>1</outputchannelindex>\n");
        xml.push_str("        </track>\n");
    }
    xml.push_str("      </audio>\n");
    xml.push_str("    </media>\n");

    // ================= SEQUENCE MARKERS (Beats + Shots) =================
    for m in &tl.markers {
        let frame = sec_to_frames(m.time_sec, tl.fps);
        xml.push_str("    <marker>\n");
        let _ = writeln!(xml, "      <name>{}</name>", escape_xml(&m.name));
        let _ = writeln!(xml, "      <comment>{}</comment>", escape_xml(&m.comment));
        let _ = writeln!(xml, "      <in>{}</in>", frame);
        xml.push_str("      <out>-1</out>\n");
        xml.push_str("    </marker>\n");
    }

    xml.push_str("  </sequence>\n");
    xml.push_str("</xmeml>\n");
    xml
}

fn write_video_clip(
    xml: &mut String,
    clip: &ClipItem,
    asset_map: &HashMap<&str, &MediaAsset>,
    defined_files: &mut HashSet<String>,
    seq_fps: f64,
    timebase: u32,
    ntsc_str: &str,
) {
    let start_f = sec_to_frames(clip.start_sec, seq_fps);
    let end_f = sec_to_frames(clip.end_sec, seq_fps).max(start_f + 1);
    let in_f = sec_to_frames(clip.source_in_sec, seq_fps);
    let out_f = sec_to_frames(clip.source_out_sec, seq_fps).max(in_f + 1);
    let dur_f = out_f - in_f;
    let ticks_in = sec_to_ppro_ticks(clip.source_in_sec);
    let ticks_out = sec_to_ppro_ticks(clip.source_out_sec).max(ticks_in + 1);

    let _ = writeln!(xml, "          <clipitem id=\"{}\">", escape_xml(&clip.id));
    let _ = writeln!(xml, "            <name>{}</name>", escape_xml(&clip.name));
    xml.push_str("            <enabled>TRUE</enabled>\n");
    let _ = writeln!(xml, "            <duration>{}</duration>", dur_f);
    xml.push_str("            <rate>\n");
    let _ = writeln!(xml, "              <timebase>{}</timebase>", timebase);
    let _ = writeln!(xml, "              <ntsc>{}</ntsc>", ntsc_str);
    xml.push_str("            </rate>\n");
    let _ = writeln!(xml, "            <start>{}</start>", start_f);
    let _ = writeln!(xml, "            <end>{}</end>", end_f);
    let _ = writeln!(xml, "            <in>{}</in>", in_f);
    let _ = writeln!(xml, "            <out>{}</out>", out_f);
    let _ = writeln!(xml, "            <pproTicksIn>{}</pproTicksIn>", ticks_in);
    let _ = writeln!(xml, "            <pproTicksOut>{}</pproTicksOut>", ticks_out);

    if let Some(asset) = asset_map.get(clip.asset_id.as_str()) {
        write_file_element(xml, asset, defined_files);
    }

    // Basic Motion filter (Scale, Center, Rotation + optional Keyframes)
    if let Some(motion) = &clip.motion {
        write_basic_motion_filter(xml, motion, in_f, seq_fps);
    }

    // Opacity filter
    if let Some(opacity) = clip.opacity {
        if (opacity - 100.0).abs() > 0.01 {
            xml.push_str("            <filter>\n");
            xml.push_str("              <effect>\n");
            xml.push_str("                <name>Opacity</name>\n");
            xml.push_str("                <effectid>opacity</effectid>\n");
            xml.push_str("                <effectcategory>motion</effectcategory>\n");
            xml.push_str("                <effecttype>motion</effecttype>\n");
            xml.push_str("                <mediatype>video</mediatype>\n");
            xml.push_str("                <parameter>\n");
            xml.push_str("                  <parameterid>opacity</parameterid>\n");
            xml.push_str("                  <name>Opacity</name>\n");
            let _ = writeln!(xml, "                  <value>{:.2}</value>", opacity);
            xml.push_str("                </parameter>\n");
            xml.push_str("              </effect>\n");
            xml.push_str("            </filter>\n");
        }
    }

    if let Some(label) = &clip.label {
        xml.push_str("            <labels>\n");
        let _ = writeln!(xml, "              <label2>{}</label2>", escape_xml(label));
        xml.push_str("            </labels>\n");
    }

    xml.push_str("          </clipitem>\n");
}

fn write_audio_clip(
    xml: &mut String,
    clip: &ClipItem,
    asset_map: &HashMap<&str, &MediaAsset>,
    defined_files: &mut HashSet<String>,
    seq_fps: f64,
    timebase: u32,
    ntsc_str: &str,
) {
    let start_f = sec_to_frames(clip.start_sec, seq_fps);
    let end_f = sec_to_frames(clip.end_sec, seq_fps).max(start_f + 1);
    let in_f = sec_to_frames(clip.source_in_sec, seq_fps);
    let out_f = sec_to_frames(clip.source_out_sec, seq_fps).max(in_f + 1);
    let dur_f = out_f - in_f;
    let ticks_in = sec_to_ppro_ticks(clip.source_in_sec);
    let ticks_out = sec_to_ppro_ticks(clip.source_out_sec).max(ticks_in + 1);

    let _ = writeln!(
        xml,
        "          <clipitem id=\"{}\" premiereChannelType=\"stereo\">",
        escape_xml(&clip.id)
    );
    let _ = writeln!(xml, "            <name>{}</name>", escape_xml(&clip.name));
    xml.push_str("            <enabled>TRUE</enabled>\n");
    let _ = writeln!(xml, "            <duration>{}</duration>", dur_f);
    xml.push_str("            <rate>\n");
    let _ = writeln!(xml, "              <timebase>{}</timebase>", timebase);
    let _ = writeln!(xml, "              <ntsc>{}</ntsc>", ntsc_str);
    xml.push_str("            </rate>\n");
    let _ = writeln!(xml, "            <start>{}</start>", start_f);
    let _ = writeln!(xml, "            <end>{}</end>", end_f);
    let _ = writeln!(xml, "            <in>{}</in>", in_f);
    let _ = writeln!(xml, "            <out>{}</out>", out_f);
    let _ = writeln!(xml, "            <pproTicksIn>{}</pproTicksIn>", ticks_in);
    let _ = writeln!(xml, "            <pproTicksOut>{}</pproTicksOut>", ticks_out);

    if let Some(asset) = asset_map.get(clip.asset_id.as_str()) {
        write_file_element(xml, asset, defined_files);
    }

    xml.push_str("            <sourcetrack>\n");
    xml.push_str("              <mediatype>audio</mediatype>\n");
    xml.push_str("              <trackindex>1</trackindex>\n");
    xml.push_str("            </sourcetrack>\n");
    xml.push_str("          </clipitem>\n");
}

fn write_file_element(
    xml: &mut String,
    asset: &MediaAsset,
    defined_files: &mut HashSet<String>,
) {
    if defined_files.contains(&asset.id) {
        let _ = writeln!(xml, "            <file id=\"{}\"/>", escape_xml(&asset.id));
        return;
    }
    defined_files.insert(asset.id.clone());

    let tb = asset.fps.round().max(1.0) as u32;
    let ntsc = if (asset.fps - 29.97).abs() < 0.05 || (asset.fps - 23.976).abs() < 0.05 {
        "TRUE"
    } else {
        "FALSE"
    };
    let dur_f = sec_to_frames(asset.duration_sec, asset.fps).max(1);
    let pathurl = to_premiere_pathurl(&asset.path);

    let _ = writeln!(xml, "            <file id=\"{}\">", escape_xml(&asset.id));
    let _ = writeln!(xml, "              <name>{}</name>", escape_xml(&asset.name));
    let _ = writeln!(xml, "              <pathurl>{}</pathurl>", escape_xml(&pathurl));
    xml.push_str("              <rate>\n");
    let _ = writeln!(xml, "                <timebase>{}</timebase>", tb);
    let _ = writeln!(xml, "                <ntsc>{}</ntsc>", ntsc);
    xml.push_str("              </rate>\n");
    let _ = writeln!(xml, "              <duration>{}</duration>", dur_f);
    xml.push_str("              <media>\n");
    xml.push_str("                <video>\n");
    xml.push_str("                  <samplecharacteristics>\n");
    xml.push_str("                    <rate>\n");
    let _ = writeln!(xml, "                      <timebase>{}</timebase>", tb);
    let _ = writeln!(xml, "                      <ntsc>{}</ntsc>", ntsc);
    xml.push_str("                    </rate>\n");
    let _ = writeln!(xml, "                    <width>{}</width>", asset.width);
    let _ = writeln!(xml, "                    <height>{}</height>", asset.height);
    xml.push_str("                  </samplecharacteristics>\n");
    xml.push_str("                </video>\n");
    if asset.has_audio {
        xml.push_str("                <audio>\n");
        xml.push_str("                  <samplecharacteristics>\n");
        xml.push_str("                    <depth>16</depth>\n");
        let _ = writeln!(
            xml,
            "                    <samplerate>{}</samplerate>",
            asset.sample_rate
        );
        xml.push_str("                  </samplecharacteristics>\n");
        let _ = writeln!(
            xml,
            "                  <channelcount>{}</channelcount>",
            asset.audio_channels.max(2)
        );
        xml.push_str("                </audio>\n");
    }
    xml.push_str("              </media>\n");
    xml.push_str("            </file>\n");
}

fn write_basic_motion_filter(
    xml: &mut String,
    motion: &MotionTransform,
    clip_in_frame: u64,
    fps: f64,
) {
    xml.push_str("            <filter>\n");
    xml.push_str("              <effect>\n");
    xml.push_str("                <name>Basic Motion</name>\n");
    xml.push_str("                <effectid>basic</effectid>\n");
    xml.push_str("                <effectcategory>motion</effectcategory>\n");
    xml.push_str("                <effecttype>motion</effecttype>\n");
    xml.push_str("                <mediatype>video</mediatype>\n");

    // Scale parameter
    xml.push_str("                <parameter>\n");
    xml.push_str("                  <parameterid>scale</parameterid>\n");
    xml.push_str("                  <name>Scale</name>\n");
    xml.push_str("                  <valuemin>0</valuemin>\n");
    xml.push_str("                  <valuemax>1000</valuemax>\n");
    let _ = writeln!(xml, "                  <value>{:.2}</value>", motion.scale);
    for kf in &motion.scale_keyframes {
        let when_f = clip_in_frame + sec_to_frames(kf.time_sec, fps);
        xml.push_str("                  <keyframe>\n");
        let _ = writeln!(xml, "                    <when>{}</when>", when_f);
        let _ = writeln!(xml, "                    <value>{:.2}</value>", kf.value);
        xml.push_str("                  </keyframe>\n");
    }
    xml.push_str("                </parameter>\n");

    // Center parameter (FCP7 relative offset: 0, 0 = center of frame)
    xml.push_str("                <parameter>\n");
    xml.push_str("                  <parameterid>center</parameterid>\n");
    xml.push_str("                  <name>Center</name>\n");
    xml.push_str("                  <value>\n");
    let _ = writeln!(xml, "                    <horiz>{:.4}</horiz>", motion.center_x);
    let _ = writeln!(xml, "                    <vert>{:.4}</vert>", motion.center_y);
    xml.push_str("                  </value>\n");
    for kf in &motion.position_keyframes {
        let when_f = clip_in_frame + sec_to_frames(kf.time_sec, fps);
        xml.push_str("                  <keyframe>\n");
        let _ = writeln!(xml, "                    <when>{}</when>", when_f);
        xml.push_str("                    <value>\n");
        let _ = writeln!(xml, "                      <horiz>{:.4}</horiz>", kf.x);
        let _ = writeln!(xml, "                      <vert>{:.4}</vert>", kf.y);
        xml.push_str("                    </value>\n");
        xml.push_str("                  </keyframe>\n");
    }
    xml.push_str("                </parameter>\n");

    // Rotation parameter
    if motion.rotation.abs() > 0.001 {
        xml.push_str("                <parameter>\n");
        xml.push_str("                  <parameterid>rotation</parameterid>\n");
        xml.push_str("                  <name>Rotation</name>\n");
        let _ = writeln!(xml, "                  <value>{:.2}</value>", motion.rotation);
        xml.push_str("                </parameter>\n");
    }

    xml.push_str("              </effect>\n");
    xml.push_str("            </filter>\n");
}

pub fn sec_to_frames(sec: f64, fps: f64) -> u64 {
    (sec.max(0.0) * fps).round() as u64
}

pub fn sec_to_ppro_ticks(sec: f64) -> u64 {
    (sec.max(0.0) * PPRO_TICKS_PER_SEC).round() as u64
}

/// Converts a Windows (`C:\Users\My File.mp4`) or POSIX (`/Users/a/b.mp4`) path into
/// Premiere-compatible `file://localhost/C:/Users/My%20File.mp4`.
pub fn to_premiere_pathurl(path: &str) -> String {
    let cleaned = path.strip_prefix(r"\\?\").unwrap_or(path).replace('\\', "/");
    let parts: Vec<String> = cleaned
        .split('/')
        .enumerate()
        .map(|(idx, seg)| {
            // Preserve Windows drive colon like `C:`
            if idx == 0 && seg.len() == 2 && seg.ends_with(':') {
                seg.to_string()
            } else {
                urlencoding::encode(seg).into_owned()
            }
        })
        .collect();
    let joined = parts.join("/");
    if joined.starts_with('/') {
        format!("file://localhost{}", joined)
    } else {
        format!("file://localhost/{}", joined)
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
