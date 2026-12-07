<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api } from "../lib/api";
  import { size } from "../lib/format";
  import ClipCard from "../components/ClipCard.svelte";
  import { flip } from "svelte/animate";
  import { cubicOut } from "svelte/easing";
  import { fade, ms } from "../lib/motion";
  import Select from "../components/ui/Select.svelte";
  import Keycap from "../components/Keycap.svelte";
  import Search from "@lucide/svelte/icons/search";
  import X from "@lucide/svelte/icons/x";
  import FolderOpen from "@lucide/svelte/icons/folder-open";
  import Film from "@lucide/svelte/icons/film";

  type Sort = "new" | "old" | "large" | "small";
  const SORTS: { value: Sort; label: string }[] = [
    { value: "new", label: "Newest first" },
    { value: "old", label: "Oldest first" },
    { value: "large", label: "Largest first" },
    { value: "small", label: "Smallest first" },
  ];

  let query = $state("");
  let sort = $state<Sort>((localStorage.getItem("glint.sort") as Sort) || "new");
  let searchEl = $state<HTMLInputElement>();

  $effect(() => localStorage.setItem("glint.sort", sort));

  // Games the clips were made in, most clips first.
  const ALL = "";
  // Not a possible game name: the "Favourites" choice in the same menu.
  const FAV = "fav";
  let game = $state(ALL);
  const favCount = $derived(app.clips.filter((c) => c.favorite).length);
  const games = $derived.by(() => {
    const n = new Map<string, number>();
    for (const c of app.clips) if (c.game) n.set(c.game, (n.get(c.game) ?? 0) + 1);
    return [...n.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  });
  const gameOptions = $derived([
    { value: ALL, label: games.length ? "All games" : "All clips" },
    ...(favCount ? [{ value: FAV, label: `Favourites (${favCount})` }] : []),
    ...games.map(([g, count]) => ({ value: g, label: `${g} (${count})` })),
  ]);
  // A game whose last clip was deleted falls back to all.
  $effect(() => {
    if (game === FAV ? !favCount : game !== ALL && !games.some(([g]) => g === game)) game = ALL;
  });

  const shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = app.clips.filter(
      (c) =>
        (game === ALL || (game === FAV ? c.favorite : c.game === game)) &&
        (!q || c.name.toLowerCase().includes(q) || (c.game ?? "").toLowerCase().includes(q)),
    );
    const by: Record<Sort, (a: (typeof list)[0], b: (typeof list)[0]) => number> = {
      new: (a, b) => b.modified - a.modified,
      old: (a, b) => a.modified - b.modified,
      large: (a, b) => b.size - a.size,
      small: (a, b) => a.size - b.size,
    };
    return list.sort(by[sort]);
  });
  const total = $derived(app.clips.reduce((n, c) => n + c.size, 0));

  function key(e: KeyboardEvent) {
    if ((e.ctrlKey && e.key.toLowerCase() === "f") || (e.key === "/" && document.activeElement?.tagName !== "INPUT")) {
      e.preventDefault();
      searchEl?.focus();
      searchEl?.select();
    }
  }
</script>

<svelte:window onkeydown={key} />

<div class="lib">
  <header class="head">
    <div>
      <h1 class="title">Library</h1>
      <p class="caption num">
        {app.clips.length} clip{app.clips.length === 1 ? "" : "s"} · {size(total)}
      </p>
    </div>
    <div class="tools">
      <label class="search">
        <Search size={14} />
        <input
          bind:this={searchEl}
          class="field"
          type="text"
          placeholder="Search clips"
          aria-label="Search clips"
          spellcheck="false"
          bind:value={query}
          onkeydown={(e) => e.key === "Escape" && (query = "")}
        />
        {#if query}
          <button class="clear" aria-label="Clear search" onclick={() => ((query = ""), searchEl?.focus())}><X size={13} /></button>
        {/if}
      </label>
      {#if games.length || favCount}
        <Select label="Show" options={gameOptions} value={game} onchange={(v) => (game = v)} width={170} />
      {/if}
      <Select label="Sort" options={SORTS} value={sort} onchange={(v) => (sort = v)} width={150} />
      <button class="icon-btn" title="Open folder" aria-label="Open clips folder" onclick={() => api.openFolder()}>
        <FolderOpen size={16} />
      </button>
    </div>
  </header>

  {#if shown.length}
    <div class="grid">
      {#each shown as clip (clip.path)}
        <div class="cell" animate:flip={{ duration: ms(200), easing: cubicOut }} in:fade={{ duration: 180 }} out:fade={{ duration: 120 }}>
          <ClipCard
            {clip}
            scrub
            onopen={(c) => (app.playing = c)}
            oncontext={(e, c) => (app.clipMenu = { x: e.clientX, y: e.clientY, clip: c })}
          />
        </div>
      {/each}
    </div>
  {:else if app.clipsLoaded}
    <div class="empty">
      {#if query || game !== ALL}
        <Search size={28} strokeWidth={1.5} />
        <p class="heading">{query ? `No clips match “${query}”` : game === FAV ? "No favourites yet" : `No clips from ${game}`}</p>
        <button class="btn sm" onclick={() => ((query = ""), (game = ALL))}>Show all clips</button>
      {:else}
        <Film size={28} strokeWidth={1.5} />
        <p class="heading">No clips yet</p>
        <p class="muted">Press <Keycap accel={app.hotkey.accelerator} size="sm" /> to save the last {app.settings?.clipLength} seconds.</p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .lib {
    max-width: 1200px;
    margin: 0 auto;
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .search {
    position: relative;
    display: flex;
    align-items: center;
  }

  .search > :global(svg) {
    position: absolute;
    left: 10px;
    color: var(--text-3);
    pointer-events: none;
  }

  .search input {
    width: 220px;
    padding-left: 30px;
    padding-right: 28px;
  }

  .clear {
    position: absolute;
    right: 6px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    color: var(--text-3);
  }

  .clear:hover {
    color: var(--text);
    background: var(--surface-hover);
  }

  .cell {
    min-width: 0;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 8px;
    margin: 24px -6px 0;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 96px 0;
    text-align: center;
    color: var(--text-3);
  }

  .empty .heading {
    margin-top: 8px;
    color: var(--text);
  }

  .empty .muted {
    display: flex;
    align-items: center;
    gap: 6px;
  }
</style>
