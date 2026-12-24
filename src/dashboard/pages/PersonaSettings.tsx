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
  const isDark = config.theme === "dark";
  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";
  const inputBg = isDark
    ? "border-slate-700 bg-slate-950 text-slate-100"
    : "border-slate-300 bg-slate-50 text-slate-900";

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
      <div className="flex items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold tracking-tight">Personality</h2>
          <p className="text-sm text-slate-400">
            Choose a preset or customize PeekChan&apos;s system prompt and language.
          </p>
        </div>

        <button
          onClick={handleResetDefault}
          className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium ${
            isDark
              ? "border-slate-700 bg-slate-900 hover:bg-slate-800"
              : "border-slate-300 bg-white hover:bg-slate-100"
          }`}
        >
          <RotateCcw className="h-3.5 w-3.5" />
          <span>Reset to Default</span>
        </button>
      </div>

      <div className="flex flex-wrap gap-2">
        {PRESETS.map((p) => (
          <button
            key={p.id}
            onClick={() => void applyPreset(p.id, p.prompt)}
            className={`rounded-xl border px-3.5 py-2 text-xs font-semibold transition ${
              config.persona.preset_id === p.id
                ? "border-sky-500 bg-sky-500/15 text-sky-400"
                : isDark
                  ? "border-slate-800 bg-slate-900 text-slate-300 hover:border-slate-700"
                  : "border-slate-200 bg-white text-slate-700"
            }`}
          >
            {p.name}
          </button>
        ))}
      </div>

      <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
        <label className="block space-y-1.5">
          <span className="text-xs font-medium text-slate-400">Language Preference</span>
          <select
            value={config.persona.language_preference}
            onChange={(e) =>
              void patchConfig((c) => ({
                ...c,
                persona: { ...c.persona, language_preference: e.target.value },
              }))
            }
            className={`w-full max-w-xs rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
          >
            <option value="auto">Auto-match user language (Default)</option>
            <option value="en">English</option>
            <option value="ja">Japanese (日本語)</option>
            <option value="zh">Chinese (中文)</option>
            <option value="vi">Vietnamese (Tiếng Việt)</option>
          </select>
        </label>

        <label className="block space-y-1.5">
          <span className="text-xs font-medium text-slate-400">System Prompt</span>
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
            className={`w-full rounded-xl border p-3.5 text-sm leading-relaxed outline-none focus:border-sky-500 ${inputBg}`}
          />
        </label>
      </div>
    </div>
  );
}
