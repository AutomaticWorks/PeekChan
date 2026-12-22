# Security Policy

PeekChan is a desktop companion that can optionally observe the screen and control mouse/keyboard input in **Computer-Use Mode**. Security and user safety are core design priorities.

---

## Security Architecture

- **Safe by Default:** PeekChan starts in **Chat-Only Mode** with zero desktop control tools exposed to the LLM.
- **Credential Isolation:** LLM, HTTP TTS, and HTTP STT API keys are stored in the OS Keychain (`keyring`)—never written to `config.json` and never sent back in plaintext to the frontend UI.
- **Scoped Asset Protocol:** Tauri's `asset://` protocol is strictly scoped to `$APPDATA/**` and `$RESOURCE/**`.
- **Untrusted Archive Hardening:** `.peekpack` imports enforce flat-filename path-traversal checks, entry-count caps, per-image caps, and total uncompressed size limits.
- **Computer-Use Guardrails:**
  - Bounded ReAct loops (`max_agent_steps`, default 15, max 50).
  - Inline speech-bubble confirmations (`Allow Once`, `Allow Session`, `Deny`) with configurable tiers.
  - Global emergency kill-switch (`Ctrl+Shift+Escape` / `Cmd+Shift+Escape`) that cancels active tasks, releases held modifier keys/buttons, and silences audio.
  - Physical mouse-grab detection (`> 150px`) that pauses execution automatically.
  - Shell commands are opt-in (`allow_shell_command: false`), enforce blocked patterns, and block shell chaining (`&&`, `||`, `;`, `|`, backticks, `$(...)`) from bypassing prefix allowlists.
  - Persistent, exportable action audit log for full transparency.

---

## Reporting a Vulnerability

If you discover a security vulnerability (for example: confirmation bypass, path traversal, credential leak, or privilege escalation):

1. **Please do NOT open a public GitHub issue** with exploit details.
2. Report it privately using GitHub **Private Vulnerability Reporting** on the repository's **Security** tab (or contact the maintainer privately).
3. Include:
   - Affected version and OS
   - Clear reproduction steps or proof-of-concept
   - Potential impact and suggested mitigation (if known)

We will acknowledge receipt promptly, investigate, and coordinate a fix and release before public disclosure.
