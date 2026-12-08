<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "./lib/state.svelte";
  import { api, errText } from "./lib/api";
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

  onMount(() => {
    app.init().catch((e) => {
      failed = errText(e);
      api.log("error", `bootstrap: ${failed}`);
    });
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
        {#key app.playing.path}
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
