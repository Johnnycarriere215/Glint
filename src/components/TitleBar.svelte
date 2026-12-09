<script lang="ts">
  import { api } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import logo from "../assets/logo.svg";
  import Minus from "@lucide/svelte/icons/minus";
  import X from "@lucide/svelte/icons/x";
</script>

<header class="titlebar" data-tauri-drag-region>
  <div class="brand" data-tauri-drag-region>
    <img src={logo} alt="" width="18" height="18" draggable="false" data-tauri-drag-region />
    <span data-tauri-drag-region>Glint</span>
  </div>
  <div class="drag" data-tauri-drag-region></div>
  <div class="controls">
    {#if app.canMinimize}
      <button class="wc" title="Minimize" aria-label="Minimize" onclick={() => api.minimize()}>
        <Minus size={16} strokeWidth={1.5} />
      </button>
    {/if}
    <button class="wc close" title="Close to tray" aria-label="Close to tray" onclick={() => api.hide()}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </div>
</header>

<style>
  .titlebar {
    grid-column: 1 / -1;
    grid-row: 1;
    display: flex;
    align-items: stretch;
    height: var(--titlebar-h);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    width: var(--sidebar-w);
    padding-left: 18px;
    font-size: 13px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }

  .brand img {
    border-radius: 5px;
    filter: drop-shadow(0 1px 2px rgba(0, 0, 0, 0.25));
  }

  .drag {
    flex: 1;
  }

  .controls {
    display: flex;
  }

  .wc {
    display: grid;
    place-items: center;
    width: 46px;
    height: 100%;
    color: var(--text-2);
    transition:
      background var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .wc:hover {
    background: var(--surface-hover);
    color: var(--text);
  }

  .wc.close:hover {
    background: #c42b1c;
    color: #fff;
  }

  .wc:active {
    opacity: 0.85;
  }

  @media (max-width: 760px) {
    .brand {
      padding-left: 0;
      justify-content: center;
    }
    .brand span {
      display: none;
    }
  }
</style>
