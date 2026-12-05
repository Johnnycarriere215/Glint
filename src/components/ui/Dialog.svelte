<script lang="ts">
  import type { Snippet } from "svelte";
  import { fade, rise } from "../../lib/motion";

  let {
    title,
    onclose,
    children,
    actions,
  }: { title: string; onclose: () => void; children: Snippet; actions: Snippet } = $props();

  let box: HTMLDivElement;

  $effect(() => {
    const prev = document.activeElement as HTMLElement | null;
    const first = box.querySelector<HTMLElement>("[data-autofocus]") ?? box.querySelector<HTMLElement>("button");
    first?.focus();
    return () => prev?.focus?.();
  });

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      onclose();
    }
  }
</script>

<div class="scrim" transition:fade={{ duration: 150 }} onpointerdown={(e) => e.target === e.currentTarget && onclose()} role="presentation">
  <div
    bind:this={box}
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-label={title}
    tabindex="-1"
    onkeydown={key}
    transition:rise={{ y: 8, duration: 200, scale: 0.98 }}
  >
    <h2 class="heading">{title}</h2>
    <div class="body">{@render children()}</div>
    <div class="actions">{@render actions()}</div>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 200;
    display: grid;
    place-items: center;
    background: var(--scrim);
  }

  .dialog {
    width: min(420px, calc(100vw - 48px));
    padding: 24px;
    border-radius: 14px;
    background: var(--popover);
    backdrop-filter: blur(32px) saturate(1.5);
    box-shadow:
      inset 0 0 0 1px var(--border-strong),
      inset 0 1px 0 var(--highlight),
      var(--shadow-lg);
  }

  .body {
    margin-top: 8px;
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 24px;
  }
</style>
