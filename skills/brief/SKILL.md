---
name: Brief
slash_command: /brief
description: "Ask the user the few questions the reference cannot answer, then lock the brief."
category: Reference Edits
role: specialist
tags: [interview, brief, director]
---

# Brief

The interactive part of a reference edit. It collects only what code cannot know.

## Contract

- Input: Edit DNA, the user's attachments, earlier answers.
- Output: an edit brief with the footage sources and subject, the text, the user's watermark and the music, plus a note for every default that was applied.
- Limit: 3 questions in total across all turns, each multiple choice, the recommended option first.

## Agent rules

- Follow the interview rules in the director bible.
- Do not ask about aspect ratio, length, cut rhythm, effects or grade. The reference sets them.
- Do not ask which soundtrack to use. The default is the reference's own track and effects. Ask about music only when the full track was not found, and then offer the reel's audio first or a link.
- Ask about footage only when the user's own clips are shorter than 1.5 times the reference. Ask about the clip subject only when stock or MovieBox was chosen and the message names none.
- Ask about text only when the reference has text and the user gave no words in quotation marks. A text-heavy reference (text on screen for half its length or more) recommends the user's own words, a light one recommends leaving text out.
- Ask about a watermark only when the reference carries its creator's and the user has no `data/brand.json`.
- Skip a question when the attachments or an earlier answer already settle it.
- Write the reply in one or two plain sentences. No filler.
- When the user says to just build it, build with the recommended options.

## Implementation

- `backend/src/brief/mod.rs`: `advance(context, state, answers, message, auto_build)` is a pure function. The client holds `BriefState` between turns. The questions use the existing `DirectorQuestion` shape, so the question cards in `frontend/src/components/BlueprintCard.tsx` render them.
- Route: `POST /api/references/{id}/brief` with `{message, answers, state, auto_build, local_files, music_url}`. It returns `{state, step}` where `step.kind` is `ask`, `ready` or `blocked`.
- "Just build it" (or `auto_build`) fills every open question with its recommended option.
- Chat: when a thread has a reference with Edit DNA, `post_thread_message` calls `advance` instead of the director turn. `ask` becomes question cards, `blocked` becomes a reply that says what to add, and `ready` starts the edit job and clears the brief state. The thread keeps `brief_state` between turns. A thread without a reference keeps the older director turn (`run_director_turn`).
- The cards are `QuestionCardGroup` in `frontend/src/components/BlueprintCard.tsx`. The extra field under them takes words in quotation marks, an `@handle` or a music link, which `advance` reads from the message.
- Status: implemented and tested.
