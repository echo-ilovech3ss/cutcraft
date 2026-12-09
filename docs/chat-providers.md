# Chat providers

The Director chat and the brief questions run on one model preset. A preset says how to reach a model. Settings has the list, and the top bar switches the active one.

## OpenCode

OpenCode already knows how to sign in to many providers. CutCraft runs it as a headless command and reads its JSON events, so any model you have set up there works in the chat without a second key.

1. Install OpenCode and sign in to the providers you use (`opencode auth login`).
2. In Settings, select the preset "OpenCode (any model you have set up)".
3. Choose "Fetch available models from endpoint". CutCraft runs `opencode models` and lists one `provider/model` per line.
4. Pick the model, for example DeepSeek Flash or GPT-OSS, and choose "Test connection".

A model name of `default` leaves the choice to OpenCode. The command CutCraft runs is:

```
opencode run --archived --format json [--model provider/model] "<instructions and message>"
```

OpenCode has no system prompt flag, so the instructions lead the message. The command runs in a scratch directory so the model cannot read the project's files. The parser reads `text` events for the reply and `step_finish` for token counts. It stops with the error text when the provider returns an error, and after the third `retry` event it gives up at once instead of waiting for the timeout.

What was checked: the `step_start`, `retry` and `error` shapes come from real runs. The `text` and `step_finish` shapes follow OpenCode's documented events. They were not seen live, because the provider routes on the development machine answered 503 during the test. If a future OpenCode release changes the event shape, the chat reports an empty reply and `opencode_tests` in `backend/src/agent/runtime.rs` is the place to update.

## OpenAI-compatible HTTP

Any server that answers `POST /chat/completions` works with the "OpenAI-compatible HTTP" protocol. Three presets ship ready to fill in:

| Preset | Base URL | Notes |
|---|---|---|
| DeepSeek | `https://api.deepseek.com/v1` | Set the key (or `DEEPSEEK_API_KEY`), choose "Fetch available models" and pick the Flash model the account lists. |
| GPT-OSS (local Ollama) | `http://127.0.0.1:11434/v1` | Run `ollama pull gpt-oss:20b` first. LM Studio, vLLM and llama.cpp servers work by changing the URL. |
| Custom endpoint | empty | Groq, Together, Fireworks, a proxy or your own. Fill in the URL, key and model. |

Keys are stored in the local config file and are not sent anywhere except the base URL you set.

## Choosing a model

The Director chat needs short, reliable answers and the brief questions are fixed in code, so a small model is enough. The heavier model work is video perception, which only the Gemini presets do. Without a vision model the pipeline still builds the edit from the DNA and the cast. It leaves subject, action and emotion labels neutral, and the casting treats a neutral label as a 0.5 match.
