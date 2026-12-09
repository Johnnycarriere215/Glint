<script lang="ts">
  // The clip context menu plus its Rename and Delete dialogs, mounted once in App.
  import { app } from "../lib/state.svelte";
  import { api, errText, type ClipInfo } from "../lib/api";
  import { size } from "../lib/format";
  import Menu, { type MenuItem } from "./ui/Menu.svelte";
  import Dialog from "./ui/Dialog.svelte";
  import Play from "@lucide/svelte/icons/play";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import FolderSearch from "@lucide/svelte/icons/folder-search";
  import Copy from "@lucide/svelte/icons/copy";
  import Star from "@lucide/svelte/icons/star";
  import Minimize2 from "@lucide/svelte/icons/minimize-2";
  import PenLine from "@lucide/svelte/icons/pen-line";
  import Trash2 from "@lucide/svelte/icons/trash-2";

  const run = (f: () => Promise<unknown>) => f().catch((e) => app.flash(errText(e), "error"));

  const copyClip = (c: ClipInfo) => run(() => api.copy(c.path).then(() => app.flash("Copied. Paste it into a chat or a folder.")));

  const items = (c: ClipInfo): MenuItem[] => [
    // Already playing it (the menu was opened on the Player's video): no need to offer it.
    ...(app.playing?.path === c.path ? [] : [{ label: "Play in Glint", icon: Play, run: () => (app.playing = c) }]),
    // Hidden when no video player is installed (Linux), since it would have nothing to open with.
    ...(app.canOpenExternally ? [{ label: "Open", icon: ExternalLink, run: () => run(() => api.open(c.path)) }] : []),
    { label: "Copy", icon: Copy, run: () => copyClip(c) },
    { label: "Shrink for Discord", icon: Minimize2, run: () => app.shrinkForDiscord(c) },
    { label: c.favorite ? "Remove from favourites" : "Add to favourites", icon: Star, run: () => app.toggleFavorite(c) },
    { label: "Show in folder", icon: FolderSearch, run: () => run(() => api.reveal(c.path)) },
    { label: "Rename…", icon: PenLine, separator: true, run: () => startRename(c) },
    { label: "Delete…", icon: Trash2, danger: true, run: () => (app.deleting = c) },
  ];

  // ---------------------------------------------------------- rename
  let name = $state("");
  let renameErr = $state<string | null>(null);
  let busy = $state(false);

  function startRename(c: ClipInfo) {
    app.renaming = c;
  }

  // Whoever opens the dialog (menu or player), start from the current name.
  $effect(() => {
    const c = app.renaming;
    if (c) {
      name = c.name.replace(/\.mp4$/i, "");
      renameErr = null;
    }
  });

  async function doRename() {
    const c = app.renaming;
    if (!c || busy) return;
    const v = name.trim();
    if (!v) {
      renameErr = "Enter a name";
      return;
    }
    if (/[<>:"/\\|?*]/.test(v)) {
      renameErr = 'Names can\'t contain < > : " / \\ | ? *';
      return;
    }
    busy = true;
    try {
      const next = await api.rename(c.path, v);
      app.clipRenamed(c.path, next);
      app.renaming = null;
    } catch (e) {
      renameErr = errText(e);
    } finally {
      busy = false;
    }
  }

  // ---------------------------------------------------------- delete
  async function doDelete() {
    const c = app.deleting;
    if (!c || busy) return;
    busy = true;
    try {
      await api.remove(c.path);
      app.clipDeleted(c.path);
      app.deleting = null;
      app.flash(app.platform === "linux" ? "Moved to the Trash" : "Moved to the Recycle Bin");
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      busy = false;
    }
  }

  function selectStem(node: HTMLInputElement) {
    node.focus();
    node.select();
  }
</script>

{#if app.clipMenu}
  <Menu x={app.clipMenu.x} y={app.clipMenu.y} items={items(app.clipMenu.clip)} onclose={() => (app.clipMenu = null)} />
{/if}

{#if app.renaming}
  <Dialog title="Rename clip" onclose={() => (app.renaming = null)}>
    <form
      class="rename"
      onsubmit={(e) => {
        e.preventDefault();
        doRename();
      }}
    >
      <div class="name-field">
        <input
          class="field"
          spellcheck="false"
          aria-label="New name"
          bind:value={name}
          oninput={() => (renameErr = null)}
          use:selectStem
          data-autofocus
        />
        <span class="ext">.mp4</span>
      </div>
      {#if renameErr}<p class="err caption">{renameErr}</p>{/if}
    </form>
    {#snippet actions()}
      <button class="btn" onclick={() => (app.renaming = null)}>Cancel</button>
      <button class="btn primary" onclick={doRename} disabled={busy || !name.trim()}>Rename</button>
    {/snippet}
  </Dialog>
{/if}

{#if app.deleting}
  <Dialog title="Delete this clip?" onclose={() => (app.deleting = null)}>
    <p>
      <strong class="fname">{app.deleting.name}</strong> ({size(app.deleting.size)}) will be moved to the {app.platform === "linux" ? "Trash" : "Recycle Bin"}. You can
      restore it from there.
    </p>
    {#snippet actions()}
      <button class="btn" onclick={() => (app.deleting = null)} data-autofocus>Cancel</button>
      <button class="btn danger" onclick={doDelete} disabled={busy}>Delete</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .name-field {
    position: relative;
    display: flex;
    align-items: center;
    margin-top: 8px;
  }

  .name-field input {
    width: 100%;
    padding-right: 48px;
  }

  .ext {
    position: absolute;
    right: 10px;
    color: var(--text-3);
    pointer-events: none;
  }

  .err {
    margin-top: 8px;
    color: var(--danger);
  }

  .fname {
    color: var(--text);
    font-weight: 600;
  }
</style>
