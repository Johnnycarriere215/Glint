<script lang="ts">
  // Click-to-record a global shortcut. All of Glint's shortcuts are released while
  // recording so pressing the current one doesn't trigger it.
  import { onDestroy } from "svelte";
  import { api } from "../lib/api";
  import Keycap from "./Keycap.svelte";
  import { keycaps } from "../lib/format";

  let {
    accel,
    onrecord,
    oncancel,
    autostart = false,
    taken,
    changeLabel = "Change",
  }: {
    accel: string | null;
    onrecord: (accel: string) => void | Promise<void>;
    oncancel?: () => void;
    autostart?: boolean;
    /** Returns a message if Glint already uses this shortcut elsewhere. */
    taken?: (accel: string) => string | null;
    changeLabel?: string;
  } = $props();

  let recording = $state(false);
  let held = $state<string[]>([]);
  let hint = $state<string | null>(null);
  let warn = $state<string | null>(null);

  const MOD_CODES = new Set(["ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight"]);
  // Keys that can be used without a modifier (they don't type text).
  const SOLO = /^(F([1-9]|1\d|2[0-4])|Pause|ScrollLock|Insert|Numpad.*|PrintScreen|Home|End|PageUp|PageDown)$/;
  // Shortcuts other gaming tools commonly use.
  const KNOWN: Record<string, string> = {
    F12: "Steam takes screenshots with F12 by default.",
    "Alt+F9": "NVIDIA's overlay uses Alt+F9 to record.",
    "Alt+F10": "NVIDIA's overlay uses Alt+F10 for instant replay.",
    "Alt+Z": "NVIDIA's overlay opens with Alt+Z.",
    "Alt+R": "AMD Software opens with Alt+R.",
    "Super+Alt+G": "Xbox Game Bar records with Win+Alt+G.",
    "Super+Alt+R": "Xbox Game Bar records with Win+Alt+R.",
    PrintScreen: "Windows opens the Snipping Tool with Print Screen.",
    "Shift+Tab": "Steam opens its overlay with Shift+Tab.",
    F11: "Most browsers and many games use F11 for fullscreen.",
  };

  function mods(e: KeyboardEvent) {
    const m: string[] = [];
    if (e.ctrlKey) m.push("Ctrl");
    if (e.altKey) m.push("Alt");
    if (e.shiftKey) m.push("Shift");
    if (e.metaKey) m.push("Super");
    return m;
  }

  function keyName(code: string): string | null {
    let m;
    if ((m = /^Key([A-Z])$/.exec(code))) return m[1];
    if ((m = /^Digit(\d)$/.exec(code))) return m[1];
    if (code === "Escape" || code === "" || code === "Unidentified") return null;
    return code;
  }

  export function start() {
    recording = true;
    held = [];
    hint = null;
    warn = null;
    api.suspendHotkey(true);
  }

  function cancel() {
    if (!recording) return;
    recording = false;
    api.suspendHotkey(false);
    oncancel?.();
  }

  async function down(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      cancel();
      return;
    }
    const m = mods(e);
    if (MOD_CODES.has(e.code)) {
      held = m;
      return;
    }
    const k = keyName(e.code);
    if (!k) return;
    if (m.length === 0 && !SOLO.test(k)) {
      held = [k];
      hint = "Add Ctrl, Alt or Shift, or use a key like F8 that doesn't type text.";
      return;
    }
    const next = [...m, k].join("+");
    const clash = next.toLowerCase() === accel?.toLowerCase() ? null : (taken?.(next) ?? null);
    if (clash) {
      held = [...m, k];
      hint = clash;
      return;
    }
    recording = false;
    warn = KNOWN[next] ?? null;
    await onrecord(next);
    // Re-register everything from the saved settings (also when nothing changed).
    api.suspendHotkey(false);
  }

  function up(e: KeyboardEvent) {
    if (recording && MOD_CODES.has(e.code)) held = mods(e);
  }

  $effect(() => {
    if (autostart) start();
  });

  onDestroy(() => {
    if (recording) api.suspendHotkey(false);
  });
</script>

<svelte:window onkeydowncapture={down} onkeyupcapture={up} onblur={cancel} />

<div class="wrap">
  <div class="rec">
    {#if recording}
      <button class="capture" onclick={cancel} aria-live="polite">
        {#if held.length}
          <span class="keys">{#each held as k, i (i)}<kbd class="kbd">{keycaps(k)[0]}</kbd>{/each}</span>
        {:else}
          <span class="prompt">Press a shortcut…</span>
        {/if}
        <span class="esc">Esc to cancel</span>
      </button>
    {:else}
      {#if accel}<Keycap {accel} />{/if}
      <button class="btn sm" onclick={start}>{changeLabel}</button>
    {/if}
  </div>
  {#if recording && hint}
    <p class="hint caption">{hint}</p>
  {:else if !recording && warn}
    <p class="hint caption">{warn} If that app is running it may react too.</p>
  {/if}
</div>

<style>
  .wrap {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
  }

  .rec {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .capture {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-width: 220px;
    height: 32px;
    padding: 0 6px 0 10px;
    border-radius: var(--radius-sm);
    background: var(--accent-softer);
    box-shadow:
      inset 0 0 0 1px var(--accent-line),
      0 0 0 3px var(--accent-softer);
    animation: pulse 1.6s var(--ease) infinite;
  }

  @keyframes pulse {
    50% {
      box-shadow:
        inset 0 0 0 1px var(--accent),
        0 0 0 4px var(--accent-soft);
    }
  }

  .keys {
    display: flex;
    gap: 4px;
  }

  .prompt {
    color: var(--text-2);
  }

  .esc {
    font-size: 11px;
    color: var(--text-3);
  }

  .hint {
    max-width: 320px;
    margin-top: 8px;
    text-align: right;
    color: var(--warning);
  }
</style>
