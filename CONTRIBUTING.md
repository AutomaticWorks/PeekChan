# Contributing to PeekChan

Thank you for your interest in contributing to **PeekChan**! Whether you are fixing a bug, adding a new TTS/LLM adapter, polishing the UI, improving accessibility/platform support, or sharing custom `.peekpack` character packs, your help is welcome.

---

## Development Setup

1. Install the platform prerequisites listed in [README.md](README.md#build-prerequisites) (Rust stable toolchain, Node.js 20+, pnpm, CMake, C/C++ compiler, and Linux system libraries if on Linux).
2. Fork and clone the repository:
   ```bash
   git clone https://github.com/Khangle272/PeekChan.git
   cd PeekChan
   pnpm install
   ```
3. Run the app in development mode:
   ```bash
   pnpm tauri dev
   ```

---

## Quality Checks Before Opening a Pull Request

Please make sure all checks pass locally before submitting a PR:

```bash
# 1. Frontend TypeScript strict check & production Vite build
pnpm build

# 2. Rust formatting check
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check

# 3. Rust Clippy lints (zero warnings)
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings

# 4. Rust unit test suite
cargo test --manifest-path src-tauri/Cargo.toml
```

---

## Coding Guidelines

- **Zero Python for Core Features:** Keep core TTS, STT, VAD, screen capture, accessibility, and input control native to the Rust backend.
- **No Large Model Weights in Git:** Never commit `.onnx`, `.bin`, `.gguf`, `.safetensors`, or model archives into the repository. Add downloadable models through the in-app Model Manager with clear upstream license notices.
- **Safety First for Computer-Use:** Any new desktop control tool must integrate with `evaluate_tool_policy`, `classify_risk`, confirmation tiers, `CancellationToken` kill-switch handling, and the action audit log.
- **Never Store Secrets in `config.json`:** All API keys and tokens must go through `SecretStore` (OS Keychain with `secrets.json` fallback).
- **Theme Parity:** Every dashboard UI addition should look clean and remain readable in both **Dark Mode** and **Light Mode**.

---

## Pull Request Process

1. Create a feature branch from `main` (e.g. `feat/linux-atspi`, `fix/voicevox-timeout`).
2. Keep commits focused and descriptive (Conventional Commits style such as `feat:`, `fix:`, `docs:`, `refactor:`, `test:` is appreciated).
3. Add or update unit tests for backend logic changes (`mood_parser`, `sentence_buffer`, `computer_use`, `characters`, `tts`, `stt`, `llm`).
4. Fill out the pull request template clearly, noting which OS(es) you tested on.

---

## Creating & Sharing Character Packs (`.peekpack`)

- Use **Avatar & Mood Studio** inside PeekChan to drag-and-drop `PNG`, `WEBP`, `GIF`, `APNG`, or `JPG` sprites and export a `.peekpack` archive.
- Only distribute character artwork that you created or have explicit rights/license to share.
