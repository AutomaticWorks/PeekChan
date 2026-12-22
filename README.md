<div align="center">
  <img src="src-tauri/resources/characters/default/idle.png" alt="PeekChan Mascot" width="148" />

  <h1>PeekChan</h1>
  <p><strong>Open-source, cross-platform anime desktop companion &amp; safety-first computer-use agent built with Rust + Tauri v2.</strong></p>

  <p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-38bdf8.svg" alt="MIT License" /></a>
    <img src="https://img.shields.io/badge/Tauri-v2-24c8db.svg" alt="Tauri v2" />
    <img src="https://img.shields.io/badge/Rust-2021-f97316.svg" alt="Rust 2021" />
    <img src="https://img.shields.io/badge/React-19-61dafb.svg" alt="React 19" />
    <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-6366f1.svg" alt="Platforms" />
  </p>
</div>

**Zero Python required:** Local multilingual neural TTS, local speech recognition (STT), Silero VAD, HiDPI screen capture, OS accessibility inspection, and mouse/keyboard automation all run natively inside the Rust backend.

---

## Table of Contents

- [Highlights](#highlights)
- [Build Prerequisites](#build-prerequisites)
- [Quick Start](#quick-start)
- [Configuring Your Brain (LLM)](#configuring-your-brain-llm)
- [Custom Anime Character Packs (.peekpack)](#adding-custom-anime-character-packs)
- [Local & External Voice (TTS & STT)](#swapping-tts--voice-input-stt--vad-models)
- [OS Permissions & Computer-Use Safety](#os-permissions--computer-use-safety)
- [Architecture Overview](#architecture-overview)
- [Contributing & Security](#contributing--security)
- [License](#license)

---

## Highlights

- **Two-Window Companion Lifecycle:** Starts as a clean desktop configuration dashboard (`1040×720`, dark & light modes). Click **Start PeekChan** to hide the dashboard to the system tray and summon a transparent, frameless, always-on-top anime avatar in the bottom-right corner (freely draggable across single or multi-monitor setups).
  - **Drag (`> 5px`)** to move anywhere; position persists across restarts and the speech bubble automatically flips at screen edges.
  - **Single-Click (`≤ 5px`)** to toggle the floating **Quick Action Pill** (`Chat`, `Talk`, `Mode`, `Mute`, `Settings / Exit Overlay`).
  - **Double-Click / Right-Click** for the context menu (*Back to Config App*, *Switch Character*, *Stop Speaking / Abort Task*, *Reset Position*, *Quit*).
- **Unlimited Dynamic Character Packs (`1` to `N` Sprites):** Use 1 single sprite, 6 sprites, or 50+ custom expressions (`PNG`, `WEBP`, `GIF`, `APNG`, `JPG`). PeekChan ships with a 16-expression built-in mascot, dynamically injects your pack's exact `[mood:<id>]` tags into the LLM prompt (or omits them for single-image packs), parses split SSE chunks cleanly without tag flicker, bounces smoothly to live audio RMS amplitude, and supports optional `_talk` mouth-open frame swaps plus `.peekpack` ZIP import/export.
- **Pluggable Brain (LLM):** Defaults to **DeepSeek** (`deepseek-flash` with native vision and tool calling), with first-class support for **OpenRouter**, **OpenAI**, **Anthropic** (native Messages API), **Google Gemini**, and 100% local engines (**Ollama**, **LM Studio**, **llama.cpp**). API keys are stored in your OS Keychain—never written to `config.json`.
- **Local Multilingual Anime TTS & Voice Input (`sherpa-onnx`):**
  - **TTS:** Built-in Model Manager with SHA-256 verification and upstream license notices for **Kokoro-82M Multilingual** (default, automatic EN/JA/ZH voice routing + optional duration-preserving WSOLA Anime Pitch/Brightness DSP), **Pocket TTS** (zero-shot `.wav` anime voice cloning on CPU), **Supertonic 3**, **Kitten TTS Mini**, custom drop-in ONNX folders (`Piper`/`VITS`/`Matcha`/`Kokoro`), plus native **VOICEVOX** and **OpenAI-Compatible `/v1/audio/speech`** adapters.
  - **STT & VAD:** Native `cpal` 16 kHz microphone capture with **SenseVoice Small**, **Whisper ONNX**, and **Silero VAD** supporting both **Push-to-Talk** (`Alt+V` default) and **Hands-Free VAD** with automatic TTS echo suppression.
- **Safety-First Computer-Use Mode:** Starts in **Chat-Only Mode** by default (zero desktop control tools exposed; optional read-only `capture_screen` peek). In **Computer-Use Mode**, combines HiDPI-aware vision screenshots + OS Accessibility Trees in a bounded ReAct loop with inline speech-bubble `[Allow Once] [Allow Session] [Deny]` confirmations, global kill-switch (`Ctrl+Shift+Escape` / `Cmd+Shift+Escape`), physical mouse-grab abort (`> 150px`), shell chaining protection, and an exportable action audit log.

---

## Build Prerequisites

### Common Tools (All Platforms)
- **Rust** (stable toolchain via [rustup](https://rustup.rs/), edition 2021)
- **Node.js** 20+ and **npm**
- **CMake** & a C/C++ compiler (required for compiling native `sherpa-onnx` bindings)

### Windows
- Visual Studio 2022 or newer Build Tools with the **Desktop development with C++** workload (MSVC + Windows SDK)
- Microsoft Edge **WebView2 Runtime** (preinstalled on Windows 10/11)

### macOS
- Xcode Command Line Tools (`xcode-select --install`)
- CMake: `brew install cmake`

### Linux (Debian / Ubuntu / Fedora / Arch)
Tauri v2, `xcap`, `enigo`, `cpal`/`rodio`, `keyring`, and the system tray require native system libraries—most notably **`libxcb`** (X11 capture/windowing) and **`libpipewire`** (Wayland screen capture via `xdg-desktop-portal`):

**Debian / Ubuntu:**
```bash
sudo apt update && sudo apt install -y \
  build-essential cmake pkg-config curl wget file \
  libwebkit2gtk-4.1-dev libssl-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev \
  libasound2-dev libudev-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-shm0-dev \
  libpipewire-0.3-dev libclang-dev \
  libxdo-dev libxtst-dev libx11-dev \
  libsecret-1-dev
```

**Fedora:**
```bash
sudo dnf install -y \
  gcc gcc-c++ cmake pkgconf-pkg-config \
  webkit2gtk4.1-devel openssl-devel gtk3-devel \
  libappindicator-gtk3-devel librsvg2-devel \
  alsa-lib-devel systemd-devel \
  libxcb-devel pipewire-devel clang-devel \
  xdotool-devel libXtst-devel libX11-devel \
  libsecret-devel
```

**Arch Linux:**
```bash
sudo pacman -S --needed \
  base-devel cmake pkgconf \
  webkit2gtk-4.1 openssl gtk3 libappindicator-gtk3 librsvg \
  alsa-lib libxcb pipewire clang xdotool libxtst libsecret
```

---

## Quick Start

```bash
# 1. Clone the repository
git clone https://github.com/Khangle272/PeekChan.git
cd PeekChan

# 2. Install frontend dependencies
npm install

# 3. Launch PeekChan in development mode (Vite + Tauri Rust backend)
npm run tauri dev

# 4. Build production bundle / installer
npm run tauri build
```

### Running Tests & Checks
```bash
# Rust unit tests (mood_parser, sentence_buffer, HiDPI coordinate mapping,
# character.json validation, safety policies, DSP, model detection, Anthropic normalization)
cargo test --manifest-path src-tauri/Cargo.toml

# Rust Clippy lint check (zero warnings)
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings

# Frontend TypeScript check & production Vite build
npm run build
```

---

## Configuring Your Brain (LLM)

1. Open **Brain (LLM)** in the dashboard (`Ctrl+3`).
2. **Cloud (Default — DeepSeek):**
   - Paste your DeepSeek API key (`sk-...`) and click **Save Key** (stored in your OS Keychain—never written to `config.json`).
   - Select **`deepseek-flash`** (Vision + Fast, recommended for Computer Use) or **`deepseek-v4-pro`** (Flagship Reasoning).
   - Click **Fetch Models (`/models`)** to auto-detect vision/reasoning badges, or click **Test Connection**.
3. **Local (100% Offline):**
   - Switch Provider to **Ollama** (`http://localhost:11434/v1`), **LM Studio** (`http://localhost:1234/v1`), or **llama.cpp** (`http://localhost:8080/v1`).
   - No API key is needed. For Ollama, click **Discover Ollama Models** to inspect installed models and automatic vision capability via `/api/tags` and `/api/show`.

---

## Adding Custom Anime Character Packs

PeekChan stores character packs in your OS app data directory (`<app_data_dir>/characters/<character_id>/`) and ships with a built-in 16-expression `PeekChan` pack out of the box.

### Option 1: Drag & Drop in Avatar Studio (Easiest)
1. Open **Avatar & Moods (Avatar Studio)** in the dashboard (`Ctrl+2`).
2. Create a new character pack or select an existing pack.
3. Drag and drop any number of `PNG`, `WEBP`, `GIF`, `APNG`, or `JPG` images (from **1** single image up to **50+** expressions).
4. Assign a short mood ID (e.g., `happy`, `coding`, `sleepy`, `smug`) and a description explaining when PeekChan should use it.
5. Optionally attach a **Talking Frame** (`talking_file`) to any mood to animate mouth movement when audio RMS crosses the speech threshold.
6. Click **Export `.peekpack`** to share your pack as a single ZIP file, or **Import `.peekpack`** to install community packs in one click.

### Option 2: Manual `character.json` Format
A `.peekpack` archive (or character folder) contains flat image files alongside a `character.json` manifest:

```json
{
  "id": "my-anime-companion",
  "name": "Aoi",
  "version": "1.0.0",
  "author": "YourName",
  "default_mood": "idle",
  "recommended_voice": {
    "engine": "kokoro",
    "voice_id": "af_kore",
    "ja_voice_id": "jf_alpha",
    "pitch_semitones": 1.5,
    "speed": 1.05
  },
  "moods": [
    {
      "id": "idle",
      "file": "idle.png",
      "talking_file": null,
      "description": "Default relaxed, friendly listening expression"
    },
    {
      "id": "happy",
      "file": "happy.png",
      "talking_file": "happy_talk.png",
      "description": "Smiling, excited, celebrating, or pleased"
    },
    {
      "id": "thinking",
      "file": "thinking.webp",
      "talking_file": null,
      "description": "Pondering, searching, or reading the screen"
    }
  ]
}
```

**Manifest validation rules:**
- `id`, `name`, and `default_mood` must be non-empty, and `default_mood` must exist in `moods`.
- At least 1 mood is required; mood IDs must be unique (case-insensitive) and contain at least one alphanumeric character.
- `file` and optional `talking_file` must be flat relative filenames (no `/`, `\`, `..`, or leading `.`) with extension `.png`, `.webp`, `.gif`, `.apng`, `.jpg`, or `.jpeg`.

---

## Swapping TTS & Voice Input (STT / VAD) Models

Open **Voice (TTS & STT)** in the dashboard (`Ctrl+4`):

### Local TTS Engines (`sherpa-onnx`, CPU-Friendly)
| Model | Languages | Approx. Size | License | Highlights |
| :--- | :--- | :--- | :--- | :--- |
| **Kokoro-82M Multilingual** *(Default)* | EN, JA, ZH, ES, FR, HI, IT, PT | ~335 MB | Apache-2.0 | Auto language-to-voice routing (`af_kore`, `jf_alpha`, `zf_xiaoni`) + Anime Pitch/Brightness DSP |
| **Pocket TTS 100M** | EN + Zero-Shot Clone | ~145 MB | CC-BY-4.0 | Upload any clean 5–10s `.wav` clip to clone an anime voice locally on CPU |
| **Supertonic 3** | 31 languages (incl. VI, JA, KO) | ~185 MB | OpenRAIL-M | Ultra-fast multilingual CPU synthesis (license notice shown before download) |
| **Kitten TTS Mini v0.8** | EN | ~83 MB | Apache-2.0 | Ultra-lightweight CPU footprint |
| **Custom Drop-In ONNX Folder** | Any | User-provided | User-provided | Auto-detects Piper / VITS / Matcha / Kokoro / ZipVoice folders |

### External HTTP TTS Engines
- **VOICEVOX (`http://127.0.0.1:50021`):** Start VOICEVOX Engine locally, select **VOICEVOX**, click **Fetch Speakers**, and choose any voice style (e.g., Zundamon, Shikoku Metan).
- **OpenAI-Compatible (`POST /v1/audio/speech`):** Point PeekChan at Kokoro-FastAPI, Qwen3-TTS, Chatterbox, Fish Audio, LocalAI, or OpenAI TTS with optional Keychain-stored Bearer token.

### Local Voice Input (STT + Silero VAD)
- Download **SenseVoice Small (int8)** (ultra-fast EN/JA/ZH/KO/YUE) or **Whisper Base / Small ONNX** (90+ languages including Vietnamese) in **Voice Input**.
- For **Hands-Free VAD**, download **Silero VAD** (`silero_vad.onnx`, ~2 MB). PeekChan automatically mutes microphone capture while she is speaking so her own voice never triggers echo loops.
- **Push-to-Talk (Default):** Hold `Alt+V` (customizable) or hold the overlay mic button, speak, and release to transcribe and send.

---

## OS Permissions & Computer-Use Safety

PeekChan starts in **Chat-Only Mode** by default. When you enable **Computer-Use Mode** (or **Screen Peek** in Chat-Only Mode), open **Computer Use** (`Ctrl+6`) to verify OS permissions and run **Test Screen & UI Tree**:

| OS | Screen Capture | Accessibility UI Tree | Mouse & Keyboard Control | Self-Exclusion from Screenshots |
| :--- | :--- | :--- | :--- | :--- |
| **Windows** | Desktop Duplication / GDI (no prompt) | Windows UI Automation (UIA) | Native `SendInput` (elevated windows require matching elevation) | `WDA_EXCLUDEFROMCAPTURE` (zero flicker) |
| **macOS** | Requires **Screen Recording** permission | Requires **Accessibility** permission | Requires **Accessibility** permission | `NSWindowSharingNone` (zero flicker) |
| **Linux (X11)** | `xcap` X11 capture | Vision screenshot fallback | `enigo` XTest / X11 input | Brief ~35ms overlay hide/restore |
| **Linux (Wayland)** | PipeWire / `xdg-desktop-portal` prompt | Vision screenshot fallback | Restricted by Wayland compositors; use X11/XWayland or input portal | Brief ~35ms overlay hide/restore |

- **Emergency Kill-Switch:** Press `Ctrl+Shift+Escape` (Windows/Linux) or `Cmd+Shift+Escape` (macOS) at any time to immediately cancel active tasks, release held modifier keys/mouse buttons, and silence TTS.
- **Mouse-Grab Abort:** Rapidly moving your physical mouse more than **150px** away from PeekChan's target automatically pauses the agent and asks whether to resume or cancel.
- **Shell Commands:** Disabled by default (`allow_shell_command: false`). Even when enabled, blocked patterns are always denied, chained shell operators (`&&`, `||`, `;`, `|`, backticks, `$(...)`) never auto-run, and non-allowlisted commands always require explicit inline confirmation.

---

## Architecture Overview

```text
PeekChan/
├── src/                        # React 19 + TypeScript (strict) + Tailwind CSS v4 + Framer Motion
│   ├── dashboard/              # Configuration app (Home, Avatar Studio, Brain, Voice, Persona, Safety, History)
│   ├── overlay/                # Transparent always-on-top companion (AvatarSprite, SpeechBubble, QuickActionPill, MiniChatInput)
│   └── shared/                 # Typed IPC client, Zustand store, ErrorBoundary
└── src-tauri/
    ├── resources/characters/default/  # Built-in 16-expression PeekChan pack
    └── src/
        ├── characters/         # Unlimited pack scanner, manifest validation, .peekpack ZIP I/O
        ├── llm/                # LlmProvider trait, OpenAI-compat (DeepSeek/Ollama/etc.), Anthropic, Keychain secrets
        ├── chat/               # Streaming orchestrator, mood_parser, sentence_buffer, persistent history
        ├── tts/                # sherpa-onnx OfflineTts, Anime Pitch DSP, rodio RMS tap, VOICEVOX/HTTP, Model Manager
        ├── stt/                # cpal 16kHz mic capture, SenseVoice/Whisper, Silero VAD, global shortcuts
        └── computer_use/       # ReAct agent loop, confirmation gate, xcap HiDPI mapping, enigo input, OS UIA/AX
```

---

## Contributing & Security

- Contributions are warmly welcome! See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup, coding guidelines, and how to create community `.peekpack` character packs.
- Found a security issue (especially around Computer-Use safety or credential handling)? Please follow [SECURITY.md](SECURITY.md) to report it responsibly.
- All participants are expected to uphold our [Code of Conduct](CODE_OF_CONDUCT.md).

---

## License

Released under the [MIT License](LICENSE). Downloaded third-party AI voice/STT models remain subject to their respective upstream licenses, which are displayed in the in-app Model Manager prior to download.
