import { memo, useEffect, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useShallow } from "zustand/react/shallow";
import {
  Check,
  ChevronDown,
  ChevronUp,
  Code2,
  Download,
  FlipHorizontal2,
  FolderPlus,
  ImagePlus,
  Mic,
  Pencil,
  Plus,
  RotateCcw,
  SlidersHorizontal,
  Star,
  Trash2,
  Upload,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { fileToBase64, tauriClient, toAssetUrl } from "../../shared/tauriClient";
import type { CharacterPack, ResolvedMood } from "../../shared/types";

export function AvatarStudio() {
  const {
    config,
    packs,
    activePack,
    patchConfig,
    patchConfigDebounced,
    refreshPacks,
    pushToast,
  } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      packs: s.packs,
      activePack: s.activePack,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      refreshPacks: s.refreshPacks,
      pushToast: s.pushToast,
    })),
  );

  const [selectedPackId, setSelectedPackId] = useState<string | null>(null);
  const [draggingOver, setDraggingOver] = useState(false);
  const [showOverlayControls, setShowOverlayControls] = useState(false);
  const [showPromptPreview, setShowPromptPreview] = useState(false);
  const [creatingPack, setCreatingPack] = useState(false);
  const [newPackName, setNewPackName] = useState("");
  const [newPackAuthor, setNewPackAuthor] = useState("");
  const [newPackFile, setNewPackFile] = useState<File | null>(null);
  const [editingMeta, setEditingMeta] = useState(false);
  const [editPackName, setEditPackName] = useState("");
  const [editPackAuthor, setEditPackAuthor] = useState("");
  const [confirmDeletePackId, setConfirmDeletePackId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const fileInputRef = useRef<HTMLInputElement | null>(null);

  if (!config) return null;
  const isDark = config.theme === "dark";

  const currentPack: CharacterPack | null =
    packs.find((p) => p.id === (selectedPackId ?? activePack?.id)) ??
    activePack ??
    packs[0] ??
    null;

  const isCurrentActive = currentPack?.id === config.active_character_id;

  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";

  const handleActivatePack = async (packId: string) => {
    try {
      await tauriClient.setActiveCharacterPack(packId);
      await refreshPacks();
      pushToast("Active character switched!", "success");
    } catch (err) {
      pushToast(`Failed to switch character: ${String(err)}`, "error");
    }
  };

  const handleUploadFiles = async (files: FileList | File[]) => {
    if (!currentPack) return;
    const arr = Array.from(files);
    if (arr.length === 0) return;

    setBusy(true);
    let added = 0;
    try {
      for (const file of arr) {
        const b64 = await fileToBase64(file);
        const stem = file.name.replace(/\.[^.]+$/, "");
        await tauriClient.addMoodImageBase64({
          packId: currentPack.id,
          moodId: stem,
          filename: file.name,
          imageBase64: b64,
          description: `${stem} expression`,
        });
        added++;
      }
      await refreshPacks();
      pushToast(
        `Added ${added} sprite${added === 1 ? "" : "s"} to ${currentPack.name}`,
        "success",
      );
    } catch (err) {
      pushToast(`Image upload error: ${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleCreatePack = async () => {
    if (!newPackName.trim() || !newPackFile) {
      pushToast("Please provide a character name and initial image.", "error");
      return;
    }
    setBusy(true);
    try {
      const b64 = await fileToBase64(newPackFile);
      const created = await tauriClient.createCharacterPack({
        name: newPackName.trim(),
        author: newPackAuthor.trim() || undefined,
        initialMoodId: "idle",
        filename: newPackFile.name,
        imageBase64: b64,
        description: "Default relaxed listening expression",
      });
      await refreshPacks();
      setSelectedPackId(created.id);
      setCreatingPack(false);
      setNewPackName("");
      setNewPackAuthor("");
      setNewPackFile(null);
      pushToast(`Created character pack "${created.name}"`, "success");
    } catch (err) {
      pushToast(`Failed to create pack: ${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleDeletePack = async (pack: CharacterPack) => {
    if (pack.is_builtin) return;
    if (confirmDeletePackId !== pack.id) {
      setConfirmDeletePackId(pack.id);
      window.setTimeout(() => {
        setConfirmDeletePackId((prev) => (prev === pack.id ? null : prev));
      }, 4000);
      return;
    }
    setConfirmDeletePackId(null);
    try {
      await tauriClient.deleteCharacterPack(pack.id);
      setSelectedPackId(null);
      await refreshPacks();
      pushToast(`Deleted "${pack.name}"`, "info");
    } catch (err) {
      pushToast(`Failed to delete pack: ${String(err)}`, "error");
    }
  };

  const handleSavePackMeta = async () => {
    if (!currentPack || !editPackName.trim()) return;
    setBusy(true);
    try {
      await tauriClient.updateCharacterPackMeta({
        packId: currentPack.id,
        name: editPackName.trim(),
        author: editPackAuthor.trim(),
      });
      setEditingMeta(false);
      await refreshPacks();
      pushToast(`Updated "${editPackName.trim()}" metadata`, "success");
    } catch (err) {
      pushToast(`Failed to update pack details: ${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleImportPeekpack = async () => {
    try {
      const selected = await open({
        multiple: false,
        title: "Import .peekpack Character Archive",
        filters: [{ name: "PeekChan Pack", extensions: ["peekpack", "zip"] }],
      });
      if (!selected || Array.isArray(selected)) return;
      const imported = await tauriClient.importPeekpack(selected);
      await refreshPacks();
      setSelectedPackId(imported.id);
      pushToast(
        `Imported "${imported.name}" (${imported.moods.length} moods)`,
        "success",
      );
    } catch (err) {
      pushToast(`Import failed: ${String(err)}`, "error");
    }
  };

  const handleExportPeekpack = async () => {
    if (!currentPack) return;
    try {
      const dest = await save({
        title: `Export ${currentPack.name}`,
        defaultPath: `${currentPack.id}.peekpack`,
        filters: [{ name: "PeekChan Pack", extensions: ["peekpack"] }],
      });
      if (!dest) return;
      await tauriClient.exportPeekpack(currentPack.id, dest);
      pushToast(`Exported ${currentPack.name} to .peekpack`, "success");
    } catch (err) {
      pushToast(`Export failed: ${String(err)}`, "error");
    }
  };

  const handleResetPosition = async () => {
    try {
      await tauriClient.resetOverlayPosition();
      pushToast("Overlay position reset to bottom-right", "success");
    } catch (err) {
      pushToast(`Reset position failed: ${String(err)}`, "error");
    }
  };

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold tracking-tight">Avatar &amp; Moods</h2>
          <p className="text-sm text-slate-400">
            Manage character packs and expression sprites. Mood tags adapt automatically.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => setCreatingPack((v) => !v)}
            className="inline-flex items-center gap-1.5 rounded-xl bg-sky-500 px-3 py-2 text-xs font-semibold text-white hover:bg-sky-400"
          >
            <FolderPlus className="h-3.5 w-3.5" />
            <span>New Pack</span>
          </button>
          <button
            type="button"
            onClick={handleImportPeekpack}
            title="Import .peekpack archive"
            className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition ${
              isDark
                ? "border-slate-700 bg-slate-900 hover:bg-slate-800"
                : "border-slate-300 bg-white hover:bg-slate-100"
            }`}
          >
            <Upload className="h-3.5 w-3.5" />
            <span>Import</span>
          </button>
          <button
            type="button"
            onClick={handleExportPeekpack}
            disabled={!currentPack}
            title="Export active pack as .peekpack"
            className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition disabled:opacity-40 ${
              isDark
                ? "border-slate-700 bg-slate-900 hover:bg-slate-800"
                : "border-slate-300 bg-white hover:bg-slate-100"
            }`}
          >
            <Download className="h-3.5 w-3.5" />
            <span>Export</span>
          </button>
        </div>
      </div>

      {/* Create New Character Pack Form */}
      {creatingPack && (
        <div className={`rounded-2xl border p-4 ${cardBg}`}>
          <h3 className="text-sm font-semibold">Create New Character Pack</h3>
          <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-3">
            <input
              type="text"
              placeholder="Character Name (e.g. AquaChan)"
              value={newPackName}
              onChange={(e) => setNewPackName(e.target.value)}
              className={`rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${
                isDark
                  ? "border-slate-700 bg-slate-950 text-slate-100"
                  : "border-slate-300 bg-slate-50 text-slate-900"
              }`}
            />
            <input
              type="text"
              placeholder="Author (optional)"
              value={newPackAuthor}
              onChange={(e) => setNewPackAuthor(e.target.value)}
              className={`rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${
                isDark
                  ? "border-slate-700 bg-slate-950 text-slate-100"
                  : "border-slate-300 bg-slate-50 text-slate-900"
              }`}
            />
            <label
              className={`flex cursor-pointer items-center justify-center gap-2 rounded-xl border border-dashed px-3 py-2 text-xs font-medium ${
                isDark
                  ? "border-slate-700 bg-slate-950/60 hover:border-sky-400"
                  : "border-slate-300 bg-slate-50 hover:border-sky-500"
              }`}
            >
              <ImagePlus className="h-4 w-4 text-sky-400" />
              <span className="truncate">
                {newPackFile ? newPackFile.name : "Pick 1st Sprite Image"}
              </span>
              <input
                type="file"
                accept=".png,.webp,.gif,.apng,.jpg,.jpeg"
                className="hidden"
                onChange={(e) => setNewPackFile(e.target.files?.[0] ?? null)}
              />
            </label>
          </div>
          <div className="mt-3 flex justify-end gap-2">
            <button
              onClick={() => setCreatingPack(false)}
              className="rounded-xl px-3 py-1.5 text-xs text-slate-400 hover:text-slate-200"
            >
              Cancel
            </button>
            <button
              disabled={busy}
              onClick={handleCreatePack}
              className="rounded-xl bg-sky-500 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-400 disabled:opacity-50"
            >
              Create Pack
            </button>
          </div>
        </div>
      )}

      {/* Character Pack Selector Strip */}
      <div className="flex flex-wrap items-center gap-2.5">
        {packs.map((pack) => {
          const thumb =
            pack.moods.find((m) => m.id === pack.default_mood) ?? pack.moods[0];
          const selected = currentPack?.id === pack.id;
          const isActive = config.active_character_id === pack.id;
          return (
            <button
              key={pack.id}
              onClick={() => setSelectedPackId(pack.id)}
              className={`flex items-center gap-2.5 rounded-2xl border px-3 py-2 text-left transition ${
                selected
                  ? "border-sky-500 bg-sky-500/15 ring-1 ring-sky-400/30"
                  : isDark
                    ? "border-slate-800 bg-slate-900/60 hover:border-slate-700"
                    : "border-slate-200 bg-white hover:border-slate-300"
              }`}
            >
              {thumb && (
                <img
                  src={toAssetUrl(thumb.file_path)}
                  alt={pack.name}
                  className="h-9 w-9 rounded-lg object-contain"
                />
              )}
              <div>
                <div className="flex items-center gap-1.5">
                  <span className="text-sm font-semibold">{pack.name}</span>
                  {isActive && (
                    <span className="rounded-full bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-emerald-400">
                      Active
                    </span>
                  )}
                </div>
                <p className="text-[11px] text-slate-400">
                  {pack.moods.length} mood{pack.moods.length === 1 ? "" : "s"}
                </p>
              </div>
            </button>
          );
        })}
      </div>

      {/* Collapsible Overlay Display Settings */}
      <div className={`rounded-2xl border ${cardBg}`}>
        <button
          type="button"
          onClick={() => setShowOverlayControls((v) => !v)}
          className="flex w-full items-center justify-between gap-3 px-4 py-3 text-left"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <SlidersHorizontal className="h-4 w-4 shrink-0 text-sky-400" />
            <span className="text-xs font-semibold">Overlay Appearance</span>
            <span className="truncate text-xs text-slate-400">
              {config.overlay.avatar_size}px &bull; {Math.round(config.overlay.opacity * 100)}%
              opacity &bull; {config.overlay.bubble_auto_fade_secs}s fade
              {config.overlay.flip_horizontal ? " • Flipped" : ""}
            </span>
          </div>
          {showOverlayControls ? (
            <ChevronUp className="h-4 w-4 shrink-0 text-slate-400" />
          ) : (
            <ChevronDown className="h-4 w-4 shrink-0 text-slate-400" />
          )}
        </button>

        {showOverlayControls && (
          <div
            className={`space-y-4 border-t p-4 ${
              isDark ? "border-slate-800/80" : "border-slate-200"
            }`}
          >
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span>Avatar Size</span>
                  <span className="font-mono text-sky-400">{config.overlay.avatar_size}px</span>
                </div>
                <input
                  type="range"
                  min={120}
                  max={420}
                  step={10}
                  value={config.overlay.avatar_size}
                  onChange={(e) => {
                    const size = Number(e.target.value);
                    patchConfigDebounced((c) => ({
                      ...c,
                      overlay: { ...c.overlay, avatar_size: size },
                    }), 140);
                  }}
                  className="mt-2 w-full accent-sky-500"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span>Opacity</span>
                  <span className="font-mono text-sky-400">
                    {Math.round(config.overlay.opacity * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  min={30}
                  max={100}
                  step={5}
                  value={Math.round(config.overlay.opacity * 100)}
                  onChange={(e) => {
                    const nextOpacity = Number(e.target.value) / 100;
                    patchConfigDebounced((c) => ({
                      ...c,
                      overlay: { ...c.overlay, opacity: nextOpacity },
                    }), 140);
                  }}
                  className="mt-2 w-full accent-sky-500"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className={isDark ? "text-slate-300" : "text-slate-600"}>
                    Speech Bubble Auto-Fade
                  </span>
                  <span className="font-mono text-sky-400">
                    {config.overlay.bubble_auto_fade_secs}s
                  </span>
                </div>
                <input
                  type="range"
                  min={3}
                  max={30}
                  step={1}
                  value={config.overlay.bubble_auto_fade_secs}
                  onChange={(e) => {
                    const secs = Number(e.target.value);
                    patchConfigDebounced((c) => ({
                      ...c,
                      overlay: { ...c.overlay, bubble_auto_fade_secs: secs },
                    }));
                  }}
                  className="mt-2 w-full accent-sky-500"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className={isDark ? "text-slate-300" : "text-slate-600"}>
                    Return to Idle Mood Delay
                  </span>
                  <span className="font-mono text-sky-400">
                    {config.overlay.idle_settle_secs}s
                  </span>
                </div>
                <input
                  type="range"
                  min={1}
                  max={15}
                  step={1}
                  value={config.overlay.idle_settle_secs}
                  onChange={(e) => {
                    const secs = Number(e.target.value);
                    patchConfigDebounced((c) => ({
                      ...c,
                      overlay: { ...c.overlay, idle_settle_secs: secs },
                    }));
                  }}
                  className="mt-2 w-full accent-sky-500"
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 pt-1">
              <button
                type="button"
                onClick={() =>
                  void patchConfig((c) => ({
                    ...c,
                    overlay: { ...c.overlay, flip_horizontal: !c.overlay.flip_horizontal },
                  }))
                }
                className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium transition ${
                  config.overlay.flip_horizontal
                    ? isDark
                      ? "border-sky-500 bg-sky-500/15 text-sky-300"
                      : "border-sky-500 bg-sky-50 text-sky-700"
                    : isDark
                      ? "border-slate-700 bg-slate-950/60 text-slate-300 hover:border-slate-600"
                      : "border-slate-300 bg-slate-50 text-slate-700 hover:bg-slate-100"
                }`}
              >
                <FlipHorizontal2 className="h-3.5 w-3.5" />
                <span>{config.overlay.flip_horizontal ? "Flipped" : "Flip Horizontal"}</span>
              </button>

              <button
                type="button"
                onClick={handleResetPosition}
                className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium transition ${
                  isDark
                    ? "border-slate-700 bg-slate-950/60 text-slate-300 hover:border-slate-600"
                    : "border-slate-300 bg-slate-50 text-slate-700 hover:bg-slate-100"
                }`}
              >
                <RotateCcw className="h-3.5 w-3.5" />
                <span>Reset Position</span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* Selected Pack Details & Unlimited Drag-and-Drop Mood Grid */}
      {currentPack && (
        <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
          <div className="flex flex-wrap items-center justify-between gap-3">
            {editingMeta ? (
              <div className="flex flex-wrap items-center gap-2">
                <input
                  value={editPackName}
                  onChange={(e) => setEditPackName(e.target.value)}
                  placeholder="Pack name"
                  className={`rounded-xl border px-2.5 py-1.5 text-xs font-semibold outline-none focus:border-sky-500 ${
                    isDark
                      ? "border-slate-700 bg-slate-950 text-slate-100"
                      : "border-slate-300 bg-slate-50 text-slate-900"
                  }`}
                />
                <input
                  value={editPackAuthor}
                  onChange={(e) => setEditPackAuthor(e.target.value)}
                  placeholder="Author"
                  className={`rounded-xl border px-2.5 py-1.5 text-xs outline-none focus:border-sky-500 ${
                    isDark
                      ? "border-slate-700 bg-slate-950 text-slate-100"
                      : "border-slate-300 bg-slate-50 text-slate-900"
                  }`}
                />
                <button
                  type="button"
                  disabled={busy || !editPackName.trim()}
                  onClick={() => void handleSavePackMeta()}
                  className="rounded-xl bg-sky-500 px-3 py-1.5 text-xs font-semibold text-white hover:bg-sky-400 disabled:opacity-50"
                >
                  Save
                </button>
                <button
                  type="button"
                  onClick={() => setEditingMeta(false)}
                  className="rounded-xl px-2 py-1.5 text-xs text-slate-400 hover:text-slate-200"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <div>
                <div className="flex items-center gap-2">
                  <h3 className="text-base font-bold">{currentPack.name}</h3>
                  <button
                    type="button"
                    title="Edit character name & author"
                    onClick={() => {
                      setEditPackName(currentPack.name);
                      setEditPackAuthor(currentPack.author);
                      setEditingMeta(true);
                    }}
                    className={`rounded-lg p-1 transition ${
                      isDark
                        ? "text-slate-400 hover:bg-slate-800 hover:text-sky-300"
                        : "text-slate-500 hover:bg-slate-100 hover:text-sky-600"
                    }`}
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </button>
                </div>
                <p className="text-xs text-slate-400">
                  By {currentPack.author} • Default mood:{" "}
                  <span className="font-mono text-sky-400">{currentPack.default_mood}</span>
                </p>
              </div>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => setShowPromptPreview((v) => !v)}
                className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium ${
                  isDark
                    ? "border-slate-700 bg-slate-950/60 hover:bg-slate-800"
                    : "border-slate-300 bg-slate-50 hover:bg-slate-100"
                }`}
              >
                <Code2 className="h-3.5 w-3.5 text-sky-400" />
                <span>{showPromptPreview ? "Hide LLM Prompt" : "Inspect LLM Mood Prompt"}</span>
              </button>

              {!isCurrentActive && (
                <button
                  type="button"
                  onClick={() => void handleActivatePack(currentPack.id)}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-500 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-emerald-400"
                >
                  <Check className="h-3.5 w-3.5" />
                  <span>Use This Character</span>
                </button>
              )}

              {!currentPack.is_builtin && (
                <button
                  type="button"
                  onClick={() => void handleDeletePack(currentPack)}
                  className={`inline-flex items-center gap-1 rounded-xl border px-3 py-1.5 text-xs font-medium transition ${
                    confirmDeletePackId === currentPack.id
                      ? "border-rose-500 bg-rose-500 text-white"
                      : isDark
                        ? "border-rose-500/30 bg-rose-500/10 text-rose-400 hover:bg-rose-500/20"
                        : "border-rose-300 bg-rose-50 text-rose-700 hover:bg-rose-100"
                  }`}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>
                    {confirmDeletePackId === currentPack.id ? "Confirm Delete?" : "Delete Pack"}
                  </span>
                </button>
              )}
            </div>
          </div>

          {showPromptPreview && (
            <pre
              className={`overflow-x-auto rounded-xl border p-3.5 font-mono text-xs leading-relaxed ${
                isDark
                  ? "border-slate-800 bg-slate-950 text-sky-300"
                  : "border-slate-200 bg-slate-100 text-slate-800"
              }`}
            >
              {currentPack.prompt_preview ||
                "// Single-image character pack: [EXPRESSION CONTROL] mood tag instructions are automatically omitted!"}
            </pre>
          )}

          {/* Compact Drag-and-Drop Multi-Image Upload Strip */}
          <div
            onDragOver={(e) => {
              e.preventDefault();
              setDraggingOver(true);
            }}
            onDragLeave={() => setDraggingOver(false)}
            onDrop={(e) => {
              e.preventDefault();
              setDraggingOver(false);
              if (e.dataTransfer.files?.length) {
                void handleUploadFiles(e.dataTransfer.files);
              }
            }}
            onClick={() => fileInputRef.current?.click()}
            className={`flex cursor-pointer items-center justify-center gap-2.5 rounded-xl border border-dashed px-4 py-3 text-center transition ${
              draggingOver
                ? "border-sky-400 bg-sky-500/15"
                : isDark
                  ? "border-slate-700/80 bg-slate-950/40 hover:border-sky-500/60"
                  : "border-slate-300 bg-slate-50 hover:border-sky-400"
            }`}
          >
            <Plus className="h-4 w-4 shrink-0 text-sky-400" />
            <span className="text-xs font-medium">
              {busy
                ? "Adding sprites..."
                : "Drop PNG, WEBP, GIF, or APNG sprites here, or click to add"}
            </span>
            <input
              ref={fileInputRef}
              type="file"
              multiple
              accept=".png,.webp,.gif,.apng,.jpg,.jpeg"
              className="hidden"
              onChange={(e) => {
                if (e.target.files?.length) {
                  void handleUploadFiles(e.target.files);
                  e.target.value = "";
                }
              }}
            />
          </div>

          {/* Mood Cards Grid — spacious 2-column grid for desktop widths */}
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {currentPack.moods.map((mood) => (
              <MoodCard
                key={mood.id}
                packId={currentPack.id}
                mood={mood}
                isDefault={currentPack.default_mood === mood.id}
                canDelete={currentPack.moods.length > 1}
                isDark={isDark}
                onChanged={refreshPacks}
                pushToast={pushToast}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

const MoodCard = memo(function MoodCard({
  packId,
  mood,
  isDefault,
  canDelete,
  isDark,
  onChanged,
  pushToast,
}: {
  packId: string;
  mood: ResolvedMood;
  isDefault: boolean;
  canDelete: boolean;
  isDark: boolean;
  onChanged: () => Promise<void>;
  pushToast: (msg: string, kind?: "info" | "success" | "error") => void;
}) {
  const [moodId, setMoodId] = useState(mood.id);
  const [description, setDescription] = useState(mood.description);
  const [dirty, setDirty] = useState(false);

  useEffect(() => {
    setMoodId(mood.id);
    setDescription(mood.description);
    setDirty(false);
  }, [packId, mood.id, mood.description]);

  const handleSave = async () => {
    try {
      await tauriClient.updateMoodMeta({
        packId,
        moodId: mood.id,
        newId: moodId !== mood.id ? moodId : undefined,
        description,
      });
      setDirty(false);
      await onChanged();
      pushToast(`Updated mood "${moodId}"`, "success");
    } catch (err) {
      pushToast(`Could not update mood: ${String(err)}`, "error");
    }
  };

  const handleSetDefault = async () => {
    try {
      await tauriClient.updateCharacterPackMeta({
        packId,
        defaultMood: mood.id,
      });
      await onChanged();
      pushToast(`Default idle mood set to "${mood.id}"`, "success");
    } catch (err) {
      pushToast(`Failed to set default mood: ${String(err)}`, "error");
    }
  };

  const handleRemove = async () => {
    try {
      await tauriClient.removeMood(packId, mood.id);
      await onChanged();
      pushToast(`Removed mood "${mood.id}"`, "info");
    } catch (err) {
      pushToast(`Could not remove mood: ${String(err)}`, "error");
    }
  };

  const handleUploadTalking = async (file: File) => {
    try {
      const b64 = await fileToBase64(file);
      await tauriClient.setMoodTalkingImage({
        packId,
        moodId: mood.id,
        filename: file.name,
        imageBase64: b64,
      });
      await onChanged();
      pushToast(`Attached talking variant for "${mood.id}"`, "success");
    } catch (err) {
      pushToast(`Failed to attach talking image: ${String(err)}`, "error");
    }
  };

  const handleClearTalking = async () => {
    try {
      await tauriClient.setMoodTalkingImage({
        packId,
        moodId: mood.id,
        filename: null,
        imageBase64: null,
      });
      await onChanged();
      pushToast(`Cleared talking variant for "${mood.id}"`, "info");
    } catch (err) {
      pushToast(`Failed to clear talking image: ${String(err)}`, "error");
    }
  };

  return (
    <div
      className={`flex flex-col gap-2.5 rounded-2xl border p-3.5 ${
        isDefault
          ? "border-sky-500/50 bg-sky-500/5"
          : isDark
            ? "border-slate-800 bg-slate-950/50"
            : "border-slate-200 bg-slate-50/70"
      }`}
    >
      <div className="flex items-start gap-3">
        <button
          type="button"
          title="Preview this mood on overlay"
          onClick={() => void tauriClient.emitPreviewMood(mood.id)}
          className={`flex h-16 w-16 shrink-0 items-center justify-center rounded-xl border p-1 transition hover:border-sky-400 ${
            isDark ? "border-slate-800 bg-slate-900" : "border-slate-200 bg-white"
          }`}
        >
          <img
            src={toAssetUrl(mood.file_path)}
            alt={mood.id}
            loading="lazy"
            decoding="async"
            className="max-h-full max-w-full object-contain"
          />
        </button>

        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex items-center gap-1.5">
            <input
              value={moodId}
              onChange={(e) => {
                setMoodId(e.target.value);
                setDirty(true);
              }}
              className={`w-full rounded-lg border px-2 py-1 font-mono text-xs font-semibold outline-none focus:border-sky-500 ${
                isDark
                  ? "border-slate-800 bg-slate-900 text-sky-300"
                  : "border-slate-200 bg-white text-sky-700"
              }`}
            />
          </div>

          <textarea
            rows={2}
            value={description}
            placeholder="Describe when PeekChan uses this mood..."
            onChange={(e) => {
              setDescription(e.target.value);
              setDirty(true);
            }}
            className={`w-full resize-none rounded-lg border px-2 py-1 text-[11px] outline-none focus:border-sky-500 ${
              isDark
                ? "border-slate-800 bg-slate-900 text-slate-300"
                : "border-slate-200 bg-white text-slate-700"
            }`}
          />
        </div>
      </div>

      {/* Footer actions */}
      <div className="flex flex-wrap items-center justify-between gap-1.5 pt-0.5 text-[11px]">
        <div className="flex items-center gap-1.5">
          <button
            onClick={handleSetDefault}
            disabled={isDefault}
            className={`inline-flex items-center gap-1 rounded-lg px-2 py-1 font-medium transition ${
              isDefault
                ? "bg-amber-500/20 text-amber-400"
                : isDark
                  ? "bg-slate-800 text-slate-300 hover:bg-slate-700"
                  : "bg-slate-200 text-slate-700 hover:bg-slate-300"
            }`}
          >
            <Star className={`h-3 w-3 ${isDefault ? "fill-current" : ""}`} />
            <span>{isDefault ? "Default" : "Set Idle"}</span>
          </button>

          {mood.talking_file ? (
            <button
              type="button"
              onClick={handleClearTalking}
              title={`Talking frame: ${mood.talking_file} (click to remove)`}
              className={`inline-flex items-center gap-1 rounded-lg px-2 py-1 font-medium transition ${
                isDark
                  ? "bg-indigo-500/20 text-indigo-300 hover:bg-indigo-500/30"
                  : "bg-indigo-100 text-indigo-700 hover:bg-indigo-200/70"
              }`}
            >
              <Mic className="h-3 w-3" />
              <span>Talk Frame ×</span>
            </button>
          ) : (
            <label
              className={`inline-flex cursor-pointer items-center gap-1 rounded-lg px-2 py-1 font-medium ${
                isDark
                  ? "bg-slate-800 text-slate-400 hover:bg-slate-700 hover:text-slate-200"
                  : "bg-slate-200 text-slate-600 hover:bg-slate-300"
              }`}
            >
              <Mic className="h-3 w-3" />
              <span>+ Talk Frame</span>
              <input
                type="file"
                accept=".png,.webp,.gif,.apng,.jpg,.jpeg"
                className="hidden"
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) void handleUploadTalking(f);
                  e.target.value = "";
                }}
              />
            </label>
          )}
        </div>

        <div className="flex items-center gap-1">
          {dirty && (
            <button
              onClick={handleSave}
              className="rounded-lg bg-sky-500 px-2.5 py-1 font-semibold text-white hover:bg-sky-400"
            >
              Save
            </button>
          )}
          <button
            disabled={!canDelete}
            onClick={handleRemove}
            title={canDelete ? "Remove mood" : "At least 1 mood is required"}
            className="rounded-lg p-1 text-slate-400 hover:bg-rose-500/15 hover:text-rose-400 disabled:opacity-30"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
});
