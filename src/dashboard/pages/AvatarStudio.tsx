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

  const currentPack: CharacterPack | null =
    packs.find((p) => p.id === (selectedPackId ?? activePack?.id)) ??
    activePack ??
    packs[0] ??
    null;

  const isCurrentActive = currentPack?.id === config.active_character_id;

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
          <h2 className="text-lg font-semibold tracking-tight text-ink">
            Avatar &amp; Moods
          </h2>
          <p className="text-[13px] text-ink-secondary">
            Manage character packs and expression sprites. Mood tags adapt automatically.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => setCreatingPack((v) => !v)}
            className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover"
          >
            <FolderPlus className="h-3.5 w-3.5" />
            <span>New Pack</span>
          </button>
          <button
            type="button"
            onClick={handleImportPeekpack}
            title="Import .peekpack archive"
            className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
          >
            <Upload className="h-3.5 w-3.5" />
            <span>Import</span>
          </button>
          <button
            type="button"
            onClick={handleExportPeekpack}
            disabled={!currentPack}
            title="Export active pack as .peekpack"
            className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink disabled:opacity-40"
          >
            <Download className="h-3.5 w-3.5" />
            <span>Export</span>
          </button>
        </div>
      </div>

      {/* Create New Character Pack Form */}
      {creatingPack && (
        <div className="rounded-xl border border-line bg-surface p-4">
          <h3 className="text-xs font-semibold text-ink">Create New Character Pack</h3>
          <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-3">
            <input
              type="text"
              placeholder="Character Name (e.g. AquaChan)"
              value={newPackName}
              onChange={(e) => setNewPackName(e.target.value)}
              className="rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
            />
            <input
              type="text"
              placeholder="Author (optional)"
              value={newPackAuthor}
              onChange={(e) => setNewPackAuthor(e.target.value)}
              className="rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
            />
            <label className="flex cursor-pointer items-center justify-center gap-2 rounded-lg border border-dashed border-line-strong bg-surface-subtle px-3 py-2 text-xs font-medium text-ink-secondary transition hover:border-accent hover:text-ink">
              <ImagePlus className="h-4 w-4 text-accent-text" />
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
              type="button"
              onClick={() => setCreatingPack(false)}
              className="rounded-lg px-3 py-1.5 text-xs text-ink-muted transition hover:text-ink"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={handleCreatePack}
              className="rounded-lg bg-accent px-4 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover disabled:opacity-50"
            >
              Create Pack
            </button>
          </div>
        </div>
      )}

      {/* Character Pack Selector Strip */}
      <div className="flex flex-wrap items-center gap-2">
        {packs.map((pack) => {
          const thumb =
            pack.moods.find((m) => m.id === pack.default_mood) ?? pack.moods[0];
          const selected = currentPack?.id === pack.id;
          const isActive = config.active_character_id === pack.id;
          return (
            <button
              key={pack.id}
              type="button"
              onClick={() => setSelectedPackId(pack.id)}
              className={`flex items-center gap-2.5 rounded-xl border px-3 py-2 text-left transition ${
                selected
                  ? "border-accent-border bg-accent-soft"
                  : "border-line bg-surface hover:border-line-strong"
              }`}
            >
              {thumb && (
                <div className="pc-studio-mat flex h-9 w-9 shrink-0 items-center justify-center rounded-md border border-line p-0.5">
                  <img
                    src={toAssetUrl(thumb.file_path)}
                    alt={pack.name}
                    className="h-8 w-8 object-contain"
                  />
                </div>
              )}
              <div>
                <div className="flex items-center gap-1.5">
                  <span className="text-[13px] font-semibold text-ink">{pack.name}</span>
                  {isActive && (
                    <span className="rounded border border-ok-border bg-ok-soft px-1.5 py-0.5 text-[10px] font-medium text-ok-text">
                      Active
                    </span>
                  )}
                </div>
                <p className="text-[11px] text-ink-muted">
                  {pack.moods.length} mood{pack.moods.length === 1 ? "" : "s"}
                </p>
              </div>
            </button>
          );
        })}
      </div>

      {/* Collapsible Overlay Display Settings */}
      <div className="rounded-xl border border-line bg-surface">
        <button
          type="button"
          onClick={() => setShowOverlayControls((v) => !v)}
          className="flex w-full items-center justify-between gap-3 px-4 py-3 text-left transition hover:bg-surface-hover/40"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <SlidersHorizontal className="h-4 w-4 shrink-0 text-ink-muted" />
            <span className="text-xs font-semibold text-ink">Overlay Appearance</span>
            <span className="truncate text-xs text-ink-muted">
              {config.overlay.avatar_size}px &middot; {Math.round(config.overlay.opacity * 100)}%
              opacity &middot; {config.overlay.bubble_auto_fade_secs}s fade
              {config.overlay.flip_horizontal ? " · Flipped" : ""}
            </span>
          </div>
          {showOverlayControls ? (
            <ChevronUp className="h-4 w-4 shrink-0 text-ink-muted" />
          ) : (
            <ChevronDown className="h-4 w-4 shrink-0 text-ink-muted" />
          )}
        </button>

        {showOverlayControls && (
          <div className="space-y-4 border-t border-line p-4">
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className="text-ink-secondary">Avatar Size</span>
                  <span className="font-mono text-ink">{config.overlay.avatar_size}px</span>
                </div>
                <input
                  type="range"
                  min={120}
                  max={420}
                  step={10}
                  value={config.overlay.avatar_size}
                  onChange={(e) => {
                    const size = Number(e.target.value);
                    patchConfigDebounced(
                      (c) => ({
                        ...c,
                        overlay: { ...c.overlay, avatar_size: size },
                      }),
                      140,
                    );
                  }}
                  className="pc-range mt-2.5 w-full"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className="text-ink-secondary">Opacity</span>
                  <span className="font-mono text-ink">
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
                    patchConfigDebounced(
                      (c) => ({
                        ...c,
                        overlay: { ...c.overlay, opacity: nextOpacity },
                      }),
                      140,
                    );
                  }}
                  className="pc-range mt-2.5 w-full"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className="text-ink-secondary">Speech Bubble Auto-Fade</span>
                  <span className="font-mono text-ink">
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
                  className="pc-range mt-2.5 w-full"
                />
              </div>

              <div>
                <div className="flex items-center justify-between text-xs font-medium">
                  <span className="text-ink-secondary">Return to Idle Mood Delay</span>
                  <span className="font-mono text-ink">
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
                  className="pc-range mt-2.5 w-full"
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
                className={`inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                  config.overlay.flip_horizontal
                    ? "border-accent-border bg-accent-soft text-accent-text"
                    : "border-line-strong bg-surface-subtle text-ink-secondary hover:bg-surface-hover hover:text-ink"
                }`}
              >
                <FlipHorizontal2 className="h-3.5 w-3.5" />
                <span>{config.overlay.flip_horizontal ? "Flipped" : "Flip Horizontal"}</span>
              </button>

              <button
                type="button"
                onClick={handleResetPosition}
                className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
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
        <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            {editingMeta ? (
              <div className="flex flex-wrap items-center gap-2">
                <input
                  value={editPackName}
                  onChange={(e) => setEditPackName(e.target.value)}
                  placeholder="Pack name"
                  className="rounded-lg border border-line-strong bg-surface-subtle px-2.5 py-1.5 text-xs font-semibold text-ink outline-none focus:border-accent"
                />
                <input
                  value={editPackAuthor}
                  onChange={(e) => setEditPackAuthor(e.target.value)}
                  placeholder="Author"
                  className="rounded-lg border border-line-strong bg-surface-subtle px-2.5 py-1.5 text-xs text-ink outline-none focus:border-accent"
                />
                <button
                  type="button"
                  disabled={busy || !editPackName.trim()}
                  onClick={() => void handleSavePackMeta()}
                  className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg hover:bg-accent-hover disabled:opacity-50"
                >
                  Save
                </button>
                <button
                  type="button"
                  onClick={() => setEditingMeta(false)}
                  className="rounded-lg px-2 py-1.5 text-xs text-ink-muted hover:text-ink"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <div>
                <div className="flex items-center gap-2">
                  <h3 className="text-sm font-semibold text-ink">{currentPack.name}</h3>
                  <button
                    type="button"
                    title="Edit character name & author"
                    onClick={() => {
                      setEditPackName(currentPack.name);
                      setEditPackAuthor(currentPack.author);
                      setEditingMeta(true);
                    }}
                    className="rounded-md p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </button>
                </div>
                <p className="text-xs text-ink-muted">
                  By {currentPack.author} &middot; Default mood:{" "}
                  <span className="font-mono text-accent-text">{currentPack.default_mood}</span>
                </p>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => setShowPromptPreview((v) => !v)}
                className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
              >
                <Code2 className="h-3.5 w-3.5 text-ink-muted" />
                <span>{showPromptPreview ? "Hide LLM Prompt" : "Inspect Mood Prompt"}</span>
              </button>

              {!isCurrentActive && (
                <button
                  type="button"
                  onClick={() => void handleActivatePack(currentPack.id)}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-ok px-3 py-1.5 text-xs font-medium text-accent-fg transition hover:brightness-110"
                >
                  <Check className="h-3.5 w-3.5" />
                  <span>Use This Character</span>
                </button>
              )}

              {!currentPack.is_builtin && (
                <button
                  type="button"
                  onClick={() => void handleDeletePack(currentPack)}
                  className={`inline-flex items-center gap-1 rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                    confirmDeletePackId === currentPack.id
                      ? "border-danger bg-danger text-accent-fg"
                      : "border-danger-border bg-danger-soft text-danger-text hover:bg-danger hover:text-accent-fg"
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
            <pre className="overflow-x-auto rounded-lg border border-line bg-surface-subtle p-3.5 font-mono text-xs leading-relaxed text-ink-secondary">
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
            className={`flex cursor-pointer items-center justify-center gap-2 rounded-lg border border-dashed px-4 py-3 text-center transition ${
              draggingOver
                ? "border-accent bg-accent-soft text-accent-text"
                : "border-line-strong bg-surface-subtle text-ink-secondary hover:border-accent hover:text-ink"
            }`}
          >
            <Plus className="h-4 w-4 shrink-0 text-accent-text" />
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

          {/* Mood Cards Grid */}
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {currentPack.moods.map((mood) => (
              <MoodCard
                key={mood.id}
                packId={currentPack.id}
                mood={mood}
                isDefault={currentPack.default_mood === mood.id}
                canDelete={currentPack.moods.length > 1}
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
  onChanged,
  pushToast,
}: {
  packId: string;
  mood: ResolvedMood;
  isDefault: boolean;
  canDelete: boolean;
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
      className={`flex flex-col gap-2.5 rounded-xl border p-3.5 ${
        isDefault
          ? "border-accent-border bg-accent-soft/50"
          : "border-line bg-surface-subtle/60"
      }`}
    >
      <div className="flex items-start gap-3">
        <button
          type="button"
          title="Preview this mood on overlay"
          onClick={() => void tauriClient.emitPreviewMood(mood.id)}
          className="pc-studio-mat flex h-16 w-16 shrink-0 items-center justify-center rounded-lg border border-line p-1 transition hover:border-accent"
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
              className="w-full rounded-md border border-line bg-surface px-2 py-1 font-mono text-xs font-semibold text-accent-text outline-none focus:border-accent"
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
            className="w-full resize-none rounded-md border border-line bg-surface px-2 py-1 text-[11px] text-ink-secondary outline-none focus:border-accent"
          />
        </div>
      </div>

      {/* Footer actions */}
      <div className="flex flex-wrap items-center justify-between gap-1.5 pt-0.5 text-[11px]">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={handleSetDefault}
            disabled={isDefault}
            className={`inline-flex items-center gap-1 rounded-md border px-2 py-1 font-medium transition ${
              isDefault
                ? "border-warn-border bg-warn-soft text-warn-text"
                : "border-line bg-surface text-ink-secondary hover:bg-surface-hover hover:text-ink"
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
              className="inline-flex items-center gap-1 rounded-md border border-agent-border bg-agent-soft px-2 py-1 font-medium text-agent-text transition hover:bg-agent hover:text-accent-fg"
            >
              <Mic className="h-3 w-3" />
              <span>Talk Frame &times;</span>
            </button>
          ) : (
            <label className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-line bg-surface px-2 py-1 font-medium text-ink-muted transition hover:bg-surface-hover hover:text-ink">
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
              type="button"
              onClick={handleSave}
              className="rounded-md bg-accent px-2.5 py-1 font-medium text-accent-fg hover:bg-accent-hover"
            >
              Save
            </button>
          )}
          <button
            type="button"
            disabled={!canDelete}
            onClick={handleRemove}
            title={canDelete ? "Remove mood" : "At least 1 mood is required"}
            className="rounded-md p-1 text-ink-muted transition hover:bg-danger-soft hover:text-danger-text disabled:opacity-30"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
});
