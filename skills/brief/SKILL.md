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
- Output: an edit brief with the footage source, the music choice, the text content and any style notes.
- Limit: 3 questions in total, each multiple choice, the recommended option first.

## Agent rules

- Follow the interview rules in the director bible.
- Do not ask about aspect ratio, length or cut rhythm. The reference sets them.
- Skip a question when the attachments or an earlier answer already settle it.
- Write the reply in one or two plain sentences. No filler.
- When the user says to just build it, build with the recommended options.

## Implementation

- State machine in `run_director_turn` (`backend/src/agent/runtime.rs`) and `backend/src/threads.rs`.
- UI: question cards in `frontend/src/components/BlueprintCard.tsx`.
- Status: the director asks up to 3 multiple-choice questions today. Adapting them to the reference DNA is the brief phase.
