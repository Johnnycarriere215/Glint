<script lang="ts" module>
  import type { Component } from "svelte";

  export interface MenuItem {
    label: string;
    icon?: Component<{ size?: number }>;
    danger?: boolean;
    separator?: boolean;
    run: () => void;
  }
</script>

<script lang="ts">
  import { tick } from "svelte";
  import { rise } from "../../lib/motion";

  let { x, y, items, onclose }: { x: number; y: number; items: MenuItem[]; onclose: () => void } = $props();

  let el = $state<HTMLDivElement>();
  let active = $state(-1);
  let pos = $state({ left: 0, top: 0 });

  $effect(() => {
    pos = { left: x, top: y };
    tick().then(() => {
      if (!el) return;
      const r = el.getBoundingClientRect();
      pos = {
        left: Math.min(x, window.innerWidth - r.width - 8),
        top: y + r.height > window.innerHeight - 8 ? Math.max(8, y - r.height) : y,
      };
      el.focus();
    });
  });

  function run(i: number) {
    // Read the item before closing: the parent may derive `items` from state
    // that closing clears.
    const item = items[i];
    onclose();
    item.run();
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onclose();
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const d = e.key === "ArrowDown" ? 1 : -1;
      active = (active + d + items.length) % items.length;
    } else if ((e.key === "Enter" || e.key === " ") && active >= 0) {
      e.preventDefault();
      run(active);
    }
  }
</script>

<svelte:window
  onpointerdown={(e) => el && !el.contains(e.target as Node) && onclose()}
  onblur={onclose}
  onresize={onclose}
  onwheel={onclose}
/>

<div
  bind:this={el}
  class="menu"
  role="menu"
  tabindex="-1"
  style:left="{pos.left}px"
  style:top="{pos.top}px"
  onkeydown={key}
  transition:rise={{ y: -4, duration: 150, scale: 0.98 }}
>
  {#each items as it, i (it.label)}
    {#if it.separator}<div class="sep"></div>{/if}
    <button
      role="menuitem"
      class:danger={it.danger}
      class:active={i === active}
      onpointermove={() => (active = i)}
      onclick={() => run(i)}
    >
      {#if it.icon}<it.icon size={15} />{/if}
      <span>{it.label}</span>
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 150;
    min-width: 188px;
    padding: 4px;
    border-radius: var(--radius-md);
    background: var(--popover);
    backdrop-filter: blur(28px) saturate(1.5);
    box-shadow:
      inset 0 0 0 1px var(--border-strong),
      var(--shadow-lg);
  }

  button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border-radius: 6px;
    text-align: left;
    color: var(--text);
  }

  button :global(svg) {
    color: var(--text-2);
  }

  button.active {
    background: var(--accent-soft);
  }

  button.danger,
  button.danger :global(svg) {
    color: var(--danger);
  }

  button.danger.active {
    background: color-mix(in srgb, var(--danger) 14%, transparent);
  }

  .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--hairline);
  }
</style>
