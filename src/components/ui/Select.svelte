<script lang="ts" generics="T extends string">
  import { tick } from "svelte";
  import { rise } from "../../lib/motion";
  import ChevronsUpDown from "@lucide/svelte/icons/chevrons-up-down";
  import Check from "@lucide/svelte/icons/check";

  let {
    options,
    value,
    onchange,
    label,
    width = 260,
    disabled = false,
  }: {
    options: { value: T; label: string; detail?: string; disabled?: boolean }[];
    value: T;
    onchange: (v: T) => void;
    label: string;
    width?: number;
    disabled?: boolean;
  } = $props();

  let open = $state(false);
  let active = $state(0);
  let trigger: HTMLButtonElement;
  let list = $state<HTMLDivElement>();
  let pos = $state({ left: 0, top: 0, width: 0, up: false });

  const current = $derived(options.find((o) => o.value === value));

  async function show() {
    if (disabled) return;
    const r = trigger.getBoundingClientRect();
    const h = Math.min(320, options.length * 36 + 8);
    const up = r.bottom + h + 8 > window.innerHeight && r.top - h - 8 > 0;
    pos = { left: r.left, top: up ? r.top - h - 4 : r.bottom + 4, width: r.width, up };
    active = Math.max(0, options.findIndex((o) => o.value === value));
    open = true;
    await tick();
    list?.focus();
    list?.querySelector<HTMLElement>(`[data-i="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function pick(i: number) {
    const o = options[i];
    if (!o || o.disabled) return;
    open = false;
    trigger.focus();
    if (o.value !== value) onchange(o.value);
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape" || e.key === "Tab") {
      open = false;
      trigger.focus();
      e.preventDefault();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const d = e.key === "ArrowDown" ? 1 : -1;
      let i = active;
      for (let n = 0; n < options.length; n++) {
        i = (i + d + options.length) % options.length;
        if (!options[i].disabled) break;
      }
      active = i;
      list?.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      pick(active);
    }
  }

  function outside(e: PointerEvent) {
    if (open && list && !list.contains(e.target as Node) && !trigger.contains(e.target as Node)) open = false;
  }
</script>

<svelte:window onpointerdown={outside} onresize={() => (open = false)} onwheel={(e) => { if (open && list && !list.contains(e.target as Node)) open = false; }} />

<button
  bind:this={trigger}
  class="select field"
  class:open
  style:width="{width}px"
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-label={label}
  {disabled}
  onclick={() => (open ? (open = false) : show())}
  onkeydown={(e) => {
    if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      show();
    }
  }}
>
  <span class="cur">{current?.label ?? "—"}</span>
  <ChevronsUpDown size={14} />
</button>

{#if open}
  <div
    bind:this={list}
    class="list"
    role="listbox"
    tabindex="-1"
    aria-label={label}
    style:left="{pos.left}px"
    style:top="{pos.top}px"
    style:min-width="{pos.width}px"
    onkeydown={key}
    transition:rise={{ y: pos.up ? 4 : -4, duration: 150, scale: 0.98 }}
  >
    {#each options as o, i (o.value)}
      <div
        class="opt"
        class:active={i === active}
        class:disabled={o.disabled}
        role="option"
        tabindex="-1"
        aria-selected={o.value === value}
        aria-disabled={o.disabled}
        data-i={i}
        onpointermove={() => !o.disabled && (active = i)}
        onclick={() => pick(i)}
        onkeydown={() => {}}
      >
        <span class="tick">{#if o.value === value}<Check size={14} />{/if}</span>
        <span class="text">
          <span>{o.label}</span>
          {#if o.detail}<span class="detail">{o.detail}</span>{/if}
        </span>
      </div>
    {/each}
  </div>
{/if}

<style>
  .select {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    max-width: 100%;
    text-align: left;
    color: var(--text);
  }

  .select :global(svg) {
    flex: none;
    color: var(--text-3);
  }

  .select:disabled {
    opacity: 0.45;
  }

  .cur {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .list {
    position: fixed;
    z-index: 100;
    max-height: 320px;
    max-width: 420px;
    overflow-y: auto;
    padding: 4px;
    border-radius: var(--radius-md);
    background: var(--popover);
    backdrop-filter: blur(28px) saturate(1.5);
    box-shadow:
      inset 0 0 0 1px var(--border-strong),
      var(--shadow-lg);
  }

  .opt {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
    padding: 6px 10px 6px 6px;
    border-radius: 6px;
  }

  .opt.active {
    background: var(--accent-soft);
  }

  .opt.disabled {
    opacity: 0.4;
  }

  .tick {
    width: 16px;
    flex: none;
    display: grid;
    place-items: center;
    color: var(--accent);
  }

  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .text > span:first-child {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .detail {
    font-size: 11px;
    color: var(--text-3);
  }
</style>
