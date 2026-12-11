# In This Town — Roblox Video Free Skill

A free **Google Antigravity** skill for creating viral-style vertical (9:16) Roblox story shorts (*"In this town, ..."*): a narrator tells a strange little story, and real Roblox characters act it out in real Roblox places.

Antigravity drives Roblox Studio directly over MCP—building places, dressing characters, syncing camera moves to spoken words, rendering frame by frame, and assembling voice + captions. **No AI video generator is used**: everything is real Roblox, powered by code you own.

The skill is a foundation, not a template. Your story, your characters and your style stay your own.

## 🎬 60-Second Demo Short ("In This Town, Saying Your Name Makes You Drop Flat!")

Watch a full **vertical (9:16) Roblox-style story short** (60-second story finished at **1.2x viral Shorts speed (~49s)** with the classic *"In This Town"* background theme and youthful narrator voice), rendered with our upgraded **[town-story-engine](https://github.com/29Sandesh/town-story-engine)** Antigravity skill (bundled Roblox avatars, spring-physics animation, multi-set scenes, foley, SFX, and viral one-word captions):

<p align="center">
  <a href="docs/demo/in-this-town-60s.mp4"><img src="docs/demo/in-this-town-preview.gif" alt="Preview of the 60s In This Town story short (click to watch with sound)" width="300"></a>
</p>

**[▶ Watch the full 60s Demo Video with sound (in-this-town-60s.mp4)](docs/demo/in-this-town-60s.mp4)**

## What you get instead of starting from zero
- **The traps, already solved.** About 75 problems that cost hours to find: flickering bodies, blurry characters, the camera inside a tree,
  captions out of sync, hidden scripts in free models, faces that render blocky, hair that silently disappears. Each with the fix.
- **Measured numbers instead of guesses.** What viral shorts of this kind had in common and what weak ones got wrong, measured frame by frame:
  the first 1.5 seconds, how many places, how the camera moves, how long a shot lasts, how loud, how fast the narrator talks.
- **A workflow that does not waste your time.** Story, voice, first place, your yes, then the rest. Built-in checks find problems before a
  30-minute render does, and token rules keep chats fast.
- **A style menu instead of one look.** Options for tone, world, faces, camera, captions, voice, graphics and sound. Pick what you like;
  everything you do not choose stays on tested defaults.

What it does **not** give you: ready-made code, characters or maps. It is knowledge: Antigravity writes your toolkit with you in the first
session (see below), guided step by step, with code for the spots where things silently go wrong.

## Quick Start

1. **Install the skill**
   Copy this folder to your global Antigravity skills directory:
   ```text
   ~/.gemini/config/skills/roblox-in-this-town/
   ```
   *(Or place it in your project's `.gemini/skills/roblox-in-this-town/` folder.)*

2. **Connect Roblox Studio**
   Enable Roblox Studio's built-in MCP server in **Assistant Settings → MCP Servers** ([Roblox MCP Guide](https://create.roblox.com/docs/studio/mcp)) and set `StarterPlayer > AvatarJointUpgrade` to `Disabled` in your place file.

3. **Start creating**
   Open Antigravity and say:
   - *"Help me make Roblox story shorts"*
   - *"Make an In This Town short: In this town, nobody is allowed to look up after midnight..."*

## Requirements
| Requirement | Purpose |
|---|---|
| **Google Antigravity** | Drives the workflow, planning, and Roblox Studio MCP |
| **Roblox Studio + MCP** | Renders scenes, poses characters, and captures frames |
| **Python 3.10+** | Runs the local render loop, plan resolver, and voice tools |
| **ffmpeg** | Assembles frames, audio, captions, and 9:16 video output |

*(Tested on Windows.)*

## What happens
**The first time (once):** Antigravity checks your setup and builds your own small toolkit in your project folder: the Studio connection,
place builders, characters, a face set, the camera, the render loop, voice, assembly and a quality report. You choose your style from the
menu and your channel's hero from a few options. This first session is long (expect several hours), but you only do it once.

**Every video:**
1. You bring the story. Antigravity shapes it into a script with the structure of the hits and changes nothing without your yes.
2. Voice: a free local text-to-speech voice, or your own recording. The spoken words become the clock of the whole video.
3. Antigravity plans and renders the **first place only** (5-15 s) and shows it to you.
4. After your yes, it does the rest, checks the finished video against measured numbers and shows it to you.

In the author's runs, once the toolkit existed, a 74 s video with 4 places took 30 minutes to the first approval and 76 minutes in total
(32 of them rendering). Use one fresh chat per video; long chats get slow and expensive.

## Good to know
- While frames render (15-35 minutes per video), Roblox Studio has to stay visible on screen; a covered window gives empty frames.
- The first session uses a lot of token usage; plan it for a day with room in your plan's limits.
- The free local voice and the word timing download their models on first use (a few hundred MB).
- In your place file, set `StarterPlayer > AvatarJointUpgrade` to Disabled once by hand (in the Properties window); code poses need it.

## What's inside
| File | What it is |
|---|---|
| `SKILL.md` | Principles, what is fixed and what is free, the workflow step by step, the time and token budget |
| `references/styles.md` | The style menu: options per area, marked tested / seen in hits / possible |
| `references/viral_patterns.md` | What viral shorts do and weak ones do not (story, hook, places, camera, look, cast, faces, captions, sound) |
| `references/story.md` | Story structure, writing rules, the hook check |
| `references/directing.md` | Staging: how to show each sentence so it is funny, exciting, mysterious, eerie or warm, without changing the story |
| `references/camera_and_shots.md` | Shot size per sentence, when to move and when to cut, distances, 9:16 framing, staging for the camera |
| `references/world_and_light.md` | Building places from Creator Store kits safely, filling them with life, light per mood, colour |
| `references/characters_and_faces.md` | Dressing characters by code, the hero and side characters, drawing your own face set, using faces well |
| `references/animation_and_effects.md` | Animation, acting, props, flicker-free effects, comic stickers |
| `references/pipeline.md` | How the toolkit fits together, with code for the spots where things silently go wrong |
| `references/troubleshooting.md` | Every bug hit so far: what you see, why, what to do |
| `references/craft.md` | Film craft research with sources (cutting, moves, framing math, acting, light) |

## Fair play
- Use your own stories and characters. Never copy another channel's characters, videos or look one to one.
- Creator Store models often contain scripts: the skill strips them before use.
- Nothing is uploaded to Roblox without your consent; never upload images you do not own.
- Add only music and sounds you have the rights to.

## License
MIT (see `LICENSE`). Roblox and Roblox Studio are trademarks of Roblox Corporation; this project is not affiliated with Roblox.
Roblox allows creators to make and monetize videos of Roblox content (check its current terms).

## Credits
Adapted and converted for **Google Antigravity** from the original repository: [https://github.com/laSenu/roblox-in-this-town](https://github.com/laSenu/roblox-in-this-town).
