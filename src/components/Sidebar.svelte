<script lang="ts">
  import { app } from "../lib/state.svelte";
  import type { Route } from "../lib/api";
  import StatusDot from "./StatusDot.svelte";
  import House from "@lucide/svelte/icons/house";
  import Clapperboard from "@lucide/svelte/icons/clapperboard";
  import Settings2 from "@lucide/svelte/icons/settings-2";
  import Gamepad2 from "@lucide/svelte/icons/gamepad-2";
  import Pause from "@lucide/svelte/icons/pause";
  import Play from "@lucide/svelte/icons/play";
  import Radio from "@lucide/svelte/icons/radio";

  const items: { id: Route; label: string; icon: typeof House }[] = [
    { id: "home", label: "Home", icon: House },
    { id: "library", label: "Library", icon: Clapperboard },
    { id: "games", label: "Games", icon: Gamepad2 },
    { id: "settings", label: "Settings", icon: Settings2 },
  ];

  const active = $derived(items.findIndex((i) => i.id === app.route));
  const st = $derived(app.status?.state);
  const label = $derived(
    st === "recording"
      ? "Recording"
      : st === "paused"
        ? app.gaming.waiting
          ? "Waiting for a game"
          : "Paused"
        : st === "error"
          ? "Recorder stopped"
          : app.status?.detecting
            ? "Finding encoder…"
            : "Starting…",
  );
  // While streaming: a live pill above the recorder status, from any page.
  const live = $derived(app.stream);
  const rec = $derived(app.recording);
  // The pills tick between backend updates.
  let now = $state(Date.now());
  let recAt = $state(Date.now());
  let liveAt = $state(Date.now());
  $effect(() => {
    void rec.elapsed;
    void rec.paused;
    recAt = Date.now();
  });
  $effect(() => {
    void live.elapsed;
    liveAt = Date.now();
  });
  $effect(() => {
    if (!app.visible || !(rec.active || live.state === "live")) return;
    const t = setInterval(() => (now = Date.now()), 500);
    return () => clearInterval(t);
  });
  const recSecs = $derived(rec.active ? rec.elapsed + (rec.paused ? 0 : Math.max(0, now - recAt) / 1000) : 0);
  const liveSecs = $derived(live.state === "live" ? live.elapsed + Math.max(0, now - liveAt) / 1000 : 0);
  const onAir = $derived(live.state === "live" || live.state === "connecting" || live.state === "reconnecting");
  const clock = (secs: number) => {
    const t = Math.floor(secs);
    const h = Math.floor(t / 3600);
    const m = Math.floor((t % 3600) / 60);
    const ss = String(t % 60).padStart(2, "0");
    return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
  };
</script>

<nav class="sidebar" aria-label="Main">
  <div class="nav" style:--i={active}>
    <span class="indicator" class:hidden={active < 0}></span>
    {#each items as it (it.id)}
      <button
        class="item"
        class:active={app.route === it.id}
        aria-current={app.route === it.id ? "page" : undefined}
        title={it.label}
        onclick={() => app.go(it.id)}
      >
        <it.icon size={16} strokeWidth={1.75} />
        <span>{it.label}</span>
        {#if it.id === "library" && app.clips.length}
          <span class="count num">{app.clips.length}</span>
        {/if}
      </button>
    {/each}
  </div>

  <div class="foot">
    {#if rec.active || rec.finishing}
      <button
        class="live rec-pill"
        class:waiting={rec.paused}
        title={rec.paused ? "Recording paused. Open Home to resume or stop." : "Recording. Open Home to pause or stop."}
        onclick={() => app.go("home")}
      >
        <span class="dot" aria-hidden="true"></span>
        {#if rec.finishing}<span>Saving recording…</span>
        {:else}<span class="tag">{rec.paused ? "Paused" : "Rec"}</span><span class="num">{clock(recSecs)}</span>{/if}
      </button>
    {/if}
    {#if onAir}
      <button
        class="live"
        class:waiting={live.state !== "live"}
        title="Streaming to {live.service}. Open Home to end the stream."
        onclick={() => app.go("home")}
      >
        <Radio size={14} />
        {#if live.state === "live"}
          <span class="tag">Live</span><span class="num">{clock(liveSecs)}</span>
        {:else}
          <span>{live.state === "connecting" ? "Connecting…" : "Reconnecting…"}</span>
        {/if}
      </button>
    {/if}
    <button
      class="rec"
      title={st === "paused" ? "Resume clipping" : "Pause clipping"}
      disabled={st !== "recording" && st !== "paused"}
      onclick={() => app.togglePause()}
    >
      <StatusDot state={st} />
      <span class="rec-label">{label}</span>
      <span class="rec-action">
        {#if st === "paused"}<Play size={14} />{:else}<Pause size={14} />{/if}
      </span>
    </button>
  </div>
</nav>

<style>
  .sidebar {
    grid-row: 2;
    grid-column: 1;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 8px 12px 16px;
  }

  .nav {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .foot {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .live {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 12px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--danger) 14%, transparent);
    color: var(--text);
    font-weight: 600;
    font-size: 12px;
  }

  .live :global(svg) {
    color: var(--danger);
  }

  .live.waiting {
    background: var(--surface);
    color: var(--text-2);
  }

  .rec-pill .dot {
    width: 8px;
    height: 8px;
    margin: 0 3px;
    border-radius: 50%;
    background: var(--danger);
    animation: rec-blink 1.6s ease-in-out infinite;
  }

  @keyframes rec-blink {
    50% {
      opacity: 0.35;
    }
  }

  .live .tag {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--danger);
    color: #fff;
    font-size: 10px;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .indicator {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    height: 32px;
    border-radius: var(--radius-sm);
    background: var(--surface-strong);
    box-shadow: inset 0 0 0 1px var(--hairline);
    transform: translateY(calc(var(--i) * 36px));
    transition: transform var(--t-slow) var(--ease);
  }

  .indicator::before {
    content: "";
    position: absolute;
    left: 0;
    top: 9px;
    width: 3px;
    height: 14px;
    border-radius: 3px;
    background: var(--accent);
  }

  .indicator.hidden {
    opacity: 0;
  }

  .item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    height: 32px;
    padding: 0 12px;
    border-radius: var(--radius-sm);
    color: var(--text-2);
    font-weight: 500;
    transition:
      color var(--t-fast) var(--ease),
      background var(--t-fast) var(--ease);
  }

  .item:hover:not(.active) {
    background: var(--surface);
    color: var(--text);
  }

  .item.active {
    color: var(--text);
  }

  .item.active :global(svg) {
    color: var(--accent);
  }

  .count {
    margin-left: auto;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-3);
  }

  .rec {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 36px;
    padding: 0 8px 0 14px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--border);
    font-size: 12px;
    font-weight: 550;
    color: var(--text-2);
    transition: background var(--t-fast) var(--ease);
  }

  .rec:hover:not(:disabled) {
    background: var(--surface-hover);
    color: var(--text);
  }

  .rec-label {
    flex: 1;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .rec-action {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 6px;
    opacity: 0;
    transition: opacity var(--t-fast) var(--ease);
  }

  .rec:hover:not(:disabled) .rec-action,
  .rec:focus-visible .rec-action {
    opacity: 1;
  }

  /* Icon-only when the window is narrow (see --sidebar-w in app.css). */
  @media (max-width: 760px) {
    .sidebar {
      padding: 8px 8px 16px;
    }
    .item {
      justify-content: center;
      padding: 0;
    }
    .item > span,
    .rec-label,
    .rec-action {
      display: none;
    }
    .rec {
      justify-content: center;
      padding: 0;
    }
  }
</style>
