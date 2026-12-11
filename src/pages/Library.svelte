<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api, errText, type ClipInfo } from "../lib/api";
  import { size, dayStart, dayLabel } from "../lib/format";
  import Dialog from "../components/ui/Dialog.svelte";
  import Copy from "@lucide/svelte/icons/copy";
  import Star from "@lucide/svelte/icons/star";
  import Trash2 from "@lucide/svelte/icons/trash-2";
  import Combine from "@lucide/svelte/icons/combine";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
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
  import FileVideo from "@lucide/svelte/icons/file-video";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";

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
  // Opened from the Games page: start filtered to that game.
  let game = $state(app.libraryGame ?? ALL);
  app.libraryGame = null;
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
  const bytes = (list: ClipInfo[]) => list.reduce((n, c) => n + c.size, 0);

  // Sorted by date, clips sit under a heading per day.
  const groups = $derived.by(() => {
    if (sort !== "new" && sort !== "old") return [{ key: 0, label: "", clips: shown }];
    const out: { key: number; label: string; clips: ClipInfo[] }[] = [];
    for (const c of shown) {
      const k = dayStart(c.modified);
      const last = out[out.length - 1];
      if (last?.key === k) last.clips.push(c);
      else out.push({ key: k, label: dayLabel(c.modified), clips: [c] });
    }
    return out;
  });

  // ---------------------------------------------------------- selection
  let selected = $state<string[]>([]);
  let anchor: string | null = null;
  const selecting = $derived(selected.length > 0);
  const picked = $derived(app.clips.filter((c) => selected.includes(c.path)));
  const allStarred = $derived(picked.length > 0 && picked.every((c) => c.favorite));
  let confirmDelete = $state(false);
  let working = $state(false);

  // Clips filtered out of view (or deleted) leave the selection.
  $effect(() => {
    const visible = new Set(shown.map((c) => c.path));
    if (selected.some((p) => !visible.has(p))) selected = selected.filter((p) => visible.has(p));
  });

  /** Click toggles one clip; Shift+click adds the range from the last one. */
  function select(c: ClipInfo, e: MouseEvent) {
    if (e.shiftKey && anchor) {
      const paths = shown.map((x) => x.path);
      const a = paths.indexOf(anchor);
      const b = paths.indexOf(c.path);
      if (a >= 0 && b >= 0) {
        selected = [...new Set([...selected, ...paths.slice(Math.min(a, b), Math.max(a, b) + 1)])];
        return;
      }
    }
    anchor = c.path;
    selected = selected.includes(c.path) ? selected.filter((p) => p !== c.path) : [...selected, c.path];
  }

  const plural = (n: number) => `${n} clip${n === 1 ? "" : "s"}`;

  async function copySelected() {
    try {
      await api.copyMany(selected);
      app.flash(`Copied ${plural(selected.length)}. Paste them into a chat or a folder.`);
    } catch (e) {
      app.flash(errText(e), "error");
    }
  }

  async function starSelected() {
    const on = !allStarred;
    try {
      for (const c of picked) if (c.favorite !== on) app.clipRenamed(c.path, await api.setFavorite(c.path, on));
      app.flash(on ? `Added ${plural(picked.length)} to favourites` : `Removed ${plural(picked.length)} from favourites`);
    } catch (e) {
      app.flash(errText(e), "error");
    }
  }

  // Joined oldest first, so the new clip plays in the order things happened.
  let joining = $state(false);
  async function joinSelected() {
    if (joining || picked.length < 2) return;
    joining = true;
    app.flash(`Joining ${plural(picked.length)}…`);
    try {
      const order = [...picked].sort((a, b) => a.modified - b.modified).map((c) => c.path);
      const out = await api.join(order);
      app.upsertClip(out);
      selected = [];
      app.flash(`Saved “${out.name.replace(/\.mp4$/i, "")}”. The originals are kept.`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      joining = false;
    }
  }

  async function deleteSelected() {
    if (working) return;
    working = true;
    let n = 0;
    for (const p of [...selected]) {
      try {
        await api.remove(p);
        app.clipDeleted(p);
        n += 1;
      } catch (e) {
        app.flash(errText(e), "error");
        break;
      }
    }
    working = false;
    confirmDelete = false;
    selected = [];
    if (n) app.flash(`Moved ${plural(n)} to the ${app.platform === "linux" ? "Trash" : "Recycle Bin"}`);
  }

  function key(e: KeyboardEvent) {
    if (app.playing || app.renaming || app.deleting || app.clipMenu || confirmDelete) return;
    const typing = document.activeElement?.tagName === "INPUT";
    if (e.key === "Escape" && selecting && !typing) {
      selected = [];
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === "a" && !typing && shown.length) {
      e.preventDefault();
      selected = shown.map((c) => c.path);
      return;
    }
    if ((e.ctrlKey && e.key.toLowerCase() === "f") || (e.key === "/" && document.activeElement?.tagName !== "INPUT")) {
      e.preventDefault();
      searchEl?.focus();
      searchEl?.select();
    }
  }

  async function pickVideo() {
    const path = await openDialog({
      title: "Open a video",
      multiple: false,
      filters: [{ name: "Videos", extensions: ["mp4", "m4v", "mov", "mkv", "webm", "avi", "flv", "ts", "mts", "m2ts", "wmv", "mpg", "mpeg", "ogv", "3gp"] }],
    }).catch(() => null);
    if (typeof path === "string") app.openVideo(path);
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
      {#if selecting}
        <div class="selbar" in:fade={{ duration: 120 }}>
          <span class="count num">{selected.length} selected · {size(bytes(picked))}</span>
          <button class="btn sm" onclick={copySelected} title="Paste them into a chat or a folder"><Copy size={14} />Copy</button>
          {#if selected.length > 1}
            <button class="btn sm" onclick={joinSelected} disabled={joining} title="One clip from these, oldest first. The originals are kept.">
              {#if joining}<LoaderCircle size={14} class="spin" />{:else}<Combine size={14} />{/if}Join
            </button>
          {/if}
          <button class="btn sm" onclick={starSelected}>
            <Star size={14} fill={allStarred ? "currentColor" : "none"} />{allStarred ? "Unstar" : "Favourite"}
          </button>
          <button class="btn sm danger" onclick={() => (confirmDelete = true)}><Trash2 size={14} />Delete…</button>
          <button class="icon-btn" title="Clear selection (Esc)" aria-label="Clear selection" onclick={() => (selected = [])}>
            <X size={16} />
          </button>
        </div>
      {:else}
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
      {#if app.platform === "linux"}
        <button class="btn sm" title="Open any video to watch, trim or edit it (or drop one onto Glint)" onclick={pickVideo}>
          <FileVideo size={14} />Open video
        </button>
      {/if}
      <button class="icon-btn" title="Open folder" aria-label="Open clips folder" onclick={() => api.openFolder()}>
        <FolderOpen size={16} />
      </button>
      {/if}
    </div>
  </header>

  {#if shown.length}
    {#each groups as g (g.key)}
      <section class="day">
        {#if g.label}
          <h2 class="day-head">
            <span>{g.label}</span>
            <span class="day-sub num">{plural(g.clips.length)} · {size(bytes(g.clips))}</span>
          </h2>
        {/if}
        <div class="grid">
          {#each g.clips as clip (clip.path)}
            <div class="cell" animate:flip={{ duration: ms(200), easing: cubicOut }} in:fade={{ duration: 180 }} out:fade={{ duration: 120 }}>
              <ClipCard
                {clip}
                scrub
                {selecting}
                selected={selected.includes(clip.path)}
                timeOnly={!!g.label}
                onselect={select}
                onopen={(c) => {
                  app.queue = shown.map((x) => x.path);
                  app.playing = c;
                }}
                oncontext={(e, c) => (app.clipMenu = { x: e.clientX, y: e.clientY, clip: c })}
                dragPaths={app.platform === "linux"
                  ? () => (selected.includes(clip.path) && selected.length > 1 ? [...selected] : [clip.path])
                  : undefined}
              />
            </div>
          {/each}
        </div>
      </section>
    {/each}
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

{#if confirmDelete}
  <Dialog title={`Delete ${plural(selected.length)}?`} onclose={() => !working && (confirmDelete = false)}>
    <p>
      {plural(selected.length)} ({size(bytes(picked))}) will be moved to the {app.platform === "linux" ? "Trash" : "Recycle Bin"}. You can restore them from there.
    </p>
    {#snippet actions()}
      <button class="btn" onclick={() => (confirmDelete = false)} disabled={working} data-autofocus>Cancel</button>
      <button class="btn danger" onclick={deleteSelected} disabled={working}>{working ? "Deleting…" : "Delete"}</button>
    {/snippet}
  </Dialog>
{/if}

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

  .selbar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 34px;
  }

  .selbar :global(.spin) {
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .count {
    margin-right: 6px;
    font-size: 13px;
    font-weight: 600;
  }

  .day {
    margin-top: 24px;
  }

  .day-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 0 0 10px;
    font-size: 14px;
    font-weight: 600;
  }

  .day-sub {
    font-size: 12px;
    font-weight: 400;
    color: var(--text-3);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 8px;
    margin: 0 -6px;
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
