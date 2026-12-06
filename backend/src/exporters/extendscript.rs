use crate::models::TimelineIR;

/// Generates a standalone Adobe Premiere Pro ExtendScript (.jsx) script that imports the
/// generated FCP7 XML + optional SRT captions into a dedicated CutCraft bin.
pub fn export_extendscript(
    tl: &TimelineIR,
    xml_path: &str,
    srt_path: Option<&str>,
) -> String {
    let xml_escaped = xml_path.replace('\\', "\\\\").replace('"', "\\\"");
    let srt_block = if let Some(sp) = srt_path {
        let sp_esc = sp.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            r#"  var srtPath = "{sp_esc}";
  if (new File(srtPath).exists) {{
    proj.importFiles([srtPath], true, bin, false);
  }}"#
        )
    } else {
        String::new()
    };

    let seq_name = tl.name.replace('"', "\\\"");

    format!(
        r#"// CutCraft Auto-Generated Adobe Premiere Pro ExtendScript
// Sequence: {seq_name} ({w}x{h} @ {fps:.3} fps)
(function() {{
  if (typeof app === "undefined" || !app.project) {{
    alert("CutCraft: Open an Adobe Premiere Pro project first.");
    return;
  }}

  var proj = app.project;
  var root = proj.rootItem;
  var binName = "CutCraft - {seq_name}";
  var bin = root.createBin(binName);

  var xmlPath = "{xml_escaped}";
  if (!new File(xmlPath).exists) {{
    alert("CutCraft XML not found: " + xmlPath);
    return;
  }}

  proj.importFiles([xmlPath], true, bin, false);
{srt_block}

  app.setSDKEventMessage("CutCraft imported timeline: {seq_name}", "info");
}})();
"#,
        seq_name = seq_name,
        w = tl.width,
        h = tl.height,
        fps = tl.fps,
        xml_escaped = xml_escaped,
        srt_block = srt_block,
    )
}
