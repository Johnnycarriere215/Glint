<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "./lib/state.svelte";
  import { api, errText, draggingOut } from "./lib/api";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import FileVideo from "@lucide/svelte/icons/file-video";
  import { rise } from "./lib/motion";
  import TitleBar from "./components/TitleBar.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Home from "./pages/Home.svelte";
  import Library from "./pages/Library.svelte";
  import Settings from "./pages/Settings.svelte";
  import Games from "./pages/Games.svelte";
  import Player from "./pages/Player.svelte";
  import ClipActions from "./components/ClipActions.svelte";
  import CircleAlert from "@lucide/svelte/icons/circle-alert";
  import Info from "@lucide/svelte/icons/info";

  let failed = $state<string | null>(null);

  // A video dropped onto Glint opens in the Player (Linux: the window hands over the paths).
  const VIDEO = /\.(mp4|m4v|mov|mkv|webm|avi|flv|ts|mts|m2ts|wmv|mpg|mpeg|ogv|3gp)$/i;
  let dropping = $state(false);

  onMount(() => {
    app.init().catch((e) => {
      failed = errText(e);
      api.log("error", `bootstrap: ${failed}`);
    });
    if (navigator.userAgent.includes("Windows")) return;
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      // Our own clip dragged back over Glint: nothing to open.
      if (draggingOut) return;
      if (p.type === "enter") dropping = p.paths.some((x) => VIDEO.test(x));
      else if (p.type === "leave") dropping = false;
      else if (p.type === "drop") {
        dropping = false;
        const videos = p.paths.filter((x) => VIDEO.test(x));
        if (!videos.length) {
          if (p.paths.length) app.flash("Drop a video file to open it", "error");
          return;
        }
        app.openVideo(videos[0]);
        if (videos.length > 1) app.flash("Opened the first video. Drop one at a time to edit each.");
      }
    });
    return () => {
      un.then((f) => f());
    };
  });
</script>

<div class="shell">
  <TitleBar />
  <Sidebar />
  <main class="pane">
    {#if app.ready}
      {#key app.route}
        <div class="page" in:rise={{ y: 8, duration: 220 }}>
          {#if app.route === "home"}
            <Home />
          {:else if app.route === "library"}
            <Library />
          {:else if app.route === "games"}
            <Games />
          {:else}
            <Settings />
          {/if}
        </div>
      {/key}
      {#if app.playing}
        {#key `${app.playing.path}:${app.playing.modified}`}
          <Player clip={app.playing} />
        {/key}
      {/if}
    {:else if failed}
      <div class="boot-error">
        <CircleAlert size={20} />
        <p>Glint couldn't start its interface: {failed}</p>
      </div>
    {/if}

    {#if app.ready}<ClipActions />{/if}

    {#if dropping}
      <div class="dropzone" transition:rise={{ y: 0, duration: 140 }}>
        <div class="drop-card">
          <FileVideo size={30} strokeWidth={1.5} />
          <p class="heading">Drop to open in Glint</p>
          <p class="caption">Watch it, trim it or edit it. The original isn't changed.</p>
        </div>
      </div>
    {/if}

    {#if app.notice}
      <div class="notice {app.notice.tone}" role="status" transition:rise={{ y: 10, duration: 200 }}>
        {#if app.notice.tone === "error"}<CircleAlert size={16} />{:else}<Info size={16} />{/if}
        <span>{app.notice.text}</span>
      </div>
    {/if}
  </main>
</div>

<style>
  .shell {
    height: 100vh;
    display: grid;
    grid-template-columns: var(--sidebar-w) minmax(0, 1fr);
    grid-template-rows: var(--titlebar-h) minmax(0, 1fr);
  }

  .pane {
    position: relative;
    grid-row: 2;
    grid-column: 2;
    overflow: hidden;
    background: var(--pane);
    border-top-left-radius: var(--radius);
    box-shadow:
      inset 1px 1px 0 var(--hairline),
      -1px -1px 0 rgba(0, 0, 0, 0.06);
  }

  .page {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 32px 40px 48px;
    scrollbar-gutter: stable;
  }

  @media (max-width: 760px) {
    .page {
      padding: 20px 16px 32px;
    }
  }

  .boot-error {
    display: flex;
    gap: 12px;
    align-items: center;
    padding: 40px;
    color: var(--text-2);
  }

  .dropzone {
    position: absolute;
    inset: 12px;
    z-index: 60;
    display: grid;
    place-items: center;
    border-radius: var(--radius);
    border: 2px dashed var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, color-mix(in srgb, var(--pane) 85%, transparent));
    backdrop-filter: blur(8px);
    pointer-events: none;
  }

  .drop-card {
    display: grid;
    justify-items: center;
    gap: 6px;
    text-align: center;
    color: var(--text);
  }

  .drop-card :global(svg) {
    color: var(--accent);
    margin-bottom: 4px;
  }

  .notice {
    position: absolute;
    left: 50%;
    bottom: 24px;
    translate: -50% 0;
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: min(560px, 80%);
    padding: 10px 16px;
    border-radius: 999px;
    background: var(--popover);
    box-shadow:
      inset 0 0 0 1px var(--border-strong),
      var(--shadow-lg);
    backdrop-filter: blur(24px) saturate(1.4);
    font-weight: 500;
    z-index: 50;
  }

  .notice.error :global(svg) {
    color: var(--danger);
    flex: none;
  }

  .notice.info :global(svg) {
    color: var(--accent);
    flex: none;
  }
</style>
