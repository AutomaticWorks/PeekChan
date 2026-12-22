# Changelog

All notable changes to **PeekChan** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-22

### Added
- **Two-Window Tauri v2 Architecture:** Configuration dashboard (`dashboard`) with Dark/Light modes, keyboard tab shortcuts (`Ctrl+1..7`), System Tray integration, and compact bounded always-on-top companion overlay (`overlay`) with persistent multi-monitor positioning and edge-aware flipping.
- **Unlimited Dynamic Character Engine:** Built-in 16-expression PeekChan mascot, Avatar & Mood Studio supporting `1..N` custom sprites (`PNG`, `WEBP`, `GIF`, `APNG`, `JPG`), optional talking-frame animation variants, `.peekpack` ZIP import/export with zip-slip & decompression limits, and automatic LLM `[mood:<id>]` prompt adaptation.
- **Pluggable Brain (LLM):** Streaming SSE chat & tool calling with DeepSeek default (`deepseek-flash`), OpenRouter, OpenAI, Anthropic (native Messages API with role normalization), Google Gemini, Ollama (auto-discovery via `/api/tags` + `/api/show`), LM Studio, llama.cpp, and OS Keychain secret storage.
- **Local Multilingual Neural TTS (`sherpa-onnx`):** Zero-Python CPU synthesis via Kokoro-82M Multilingual (default with EN/JA/ZH auto-routing), Pocket TTS zero-shot `.wav` cloning, Supertonic 3, Kitten TTS Mini, custom ONNX drop-ins, optional WSOLA Anime Pitch/Brightness DSP, `rodio` 20 Hz RMS talking-bounce tap, barge-in cancellation, plus native VOICEVOX and OpenAI-compatible HTTP TTS adapters.
- **Local Voice Input (STT + Silero VAD):** Native `cpal` 16 kHz capture, SenseVoice Small, Whisper ONNX, Silero VAD, global Push-to-Talk shortcut (`Alt+V`), Hands-Free VAD with automatic TTS echo suppression, and OpenAI-compatible HTTP STT fallback.
- **Safety-First Computer-Use Agent:** Chat-Only default with optional read-only screen peek; bounded ReAct loop combining HiDPI `xcap` screenshots (zero-flicker self-exclusion on Windows/macOS), OS Accessibility UI Trees (Windows UIA / macOS AX), `enigo` mouse/keyboard control, inline speech-bubble confirmations, global kill-switch (`Ctrl+Shift+Escape` / `Cmd+Shift+Escape`), mouse-grab abort (`> 150px`), shell chaining guard, and exportable action audit log.
