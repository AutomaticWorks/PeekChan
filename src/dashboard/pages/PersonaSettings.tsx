import { RotateCcw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";

const PRESETS = [
  {
    id: "genki-default",
    name: "Genki PeekChan (Default)",
    prompt: "",
  },
  {
    id: "tsundere",
    name: "Tsundere Helper",
    prompt:
      "You are PeekChan, a slightly tsundere yet genuinely helpful anime desktop companion. Act mildly flustered when praised, keep replies punchy and conversational (1–3 short sentences), and always get the user's task done reliably.",
  },
  {
    id: "kuudere",
    name: "Calm Kuudere",
    prompt:
      "You are PeekChan, a calm, observant, softly spoken anime desktop companion. Keep spoken replies serene, concise, and clear (1–3 sentences), with subtle warmth underneath your composed tone.",
  },
  {
    id: "concise",
    name: "Concise Assistant",
    prompt:
      "You are PeekChan, a crisp and efficient desktop assistant with a friendly anime avatar. Give direct 1–2 sentence spoken answers unless deeper detail is requested.",
  },
];

export function PersonaSettings() {
  const { config, patchConfig, patchConfigDebounced, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      pushToast: s.pushToast,
    })),
  );
  if (!config) return null;

  const handleResetDefault = async () => {
    const def = await tauriClient.getDefaultSystemPrompt();
    await patchConfig((c) => ({
      ...c,
      persona: { ...c.persona, preset_id: "genki-default", system_prompt: def },
    }));
    pushToast("Reset personality prompt to default", "success");
  };

  const applyPreset = async (id: string, prompt: string) => {
    const text = id === "genki-default" ? await tauriClient.getDefaultSystemPrompt() : prompt;
    await patchConfig((c) => ({
      ...c,
      persona: { ...c.persona, preset_id: id, system_prompt: text },
    }));
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight text-ink">Personality</h2>
          <p className="text-[13px] text-ink-secondary">
            Choose a preset or customize PeekChan&apos;s system prompt and language.
          </p>
        </div>

        <button
          type="button"
          onClick={handleResetDefault}
          className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
        >
          <RotateCcw className="h-3.5 w-3.5" />
          <span>Reset to Default</span>
        </button>
      </div>

      <div className="flex flex-wrap gap-2">
        {PRESETS.map((p) => {
          const selected = config.persona.preset_id === p.id;
          return (
            <button
              key={p.id}
              type="button"
              onClick={() => void applyPreset(p.id, p.prompt)}
              className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                selected
                  ? "border-accent-border bg-accent-soft text-accent-text"
                  : "border-line bg-surface text-ink-secondary hover:border-line-strong hover:text-ink"
              }`}
            >
              {p.name}
            </button>
          );
        })}
      </div>

      <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
        <label className="block space-y-1.5">
          <span className="text-xs font-medium text-ink-secondary">Language Preference</span>
          <select
            value={config.persona.language_preference}
            onChange={(e) =>
              void patchConfig((c) => ({
                ...c,
                persona: { ...c.persona, language_preference: e.target.value },
              }))
            }
            className="w-full max-w-xs rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
          >
            <option value="auto" className="bg-surface text-ink">
              Auto-match user language (Default)
            </option>
            <option value="en" className="bg-surface text-ink">
              English
            </option>
            <option value="ja" className="bg-surface text-ink">
              Japanese (日本語)
            </option>
            <option value="zh" className="bg-surface text-ink">
              Chinese (中文)
            </option>
            <option value="vi" className="bg-surface text-ink">
              Vietnamese (Tiếng Việt)
            </option>
          </select>
        </label>

        <label className="block space-y-1.5">
          <span className="text-xs font-medium text-ink-secondary">System Prompt</span>
          <textarea
            rows={10}
            value={config.persona.system_prompt}
            onChange={(e) => {
              const nextPrompt = e.target.value;
              patchConfigDebounced((c) => ({
                ...c,
                persona: {
                  ...c.persona,
                  preset_id: "custom",
                  system_prompt: nextPrompt,
                },
              }));
            }}
            className="w-full rounded-lg border border-line-strong bg-surface-subtle p-3.5 text-[13px] leading-relaxed text-ink outline-none focus:border-accent"
          />
        </label>
      </div>
    </div>
  );
}
