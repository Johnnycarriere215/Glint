<script lang="ts" generics="T extends string | number">
  let {
    options,
    value,
    onchange,
    label,
  }: {
    options: { value: T; label: string; hint?: string }[];
    value: T | null;
    onchange: (v: T) => void;
    label: string;
  } = $props();

  const index = $derived(options.findIndex((o) => o.value === value));

  function key(e: KeyboardEvent) {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const d = e.key === "ArrowRight" ? 1 : -1;
    const i = Math.max(0, Math.min(options.length - 1, (index < 0 ? 0 : index) + d));
    onchange(options[i].value);
  }
</script>

<div class="seg" role="radiogroup" aria-label={label} tabindex="0" onkeydown={key} style:--n={options.length}>
  {#if index >= 0}
    <span class="thumb" style:--i={index}></span>
  {/if}
  {#each options as o (o.value)}
    <button
      role="radio"
      aria-checked={o.value === value}
      tabindex="-1"
      class:active={o.value === value}
      title={o.hint}
      onclick={() => onchange(o.value)}>{o.label}</button
    >
  {/each}
</div>

<style>
  .seg {
    position: relative;
    display: grid;
    /* 1fr (not minmax(0, 1fr)): equal columns as wide as the longest label. */
    grid-template-columns: repeat(var(--n), 1fr);
    height: 32px;
    padding: 2px;
    border-radius: var(--radius-sm);
    background: var(--field);
    box-shadow: inset 0 0 0 1px var(--border);
    min-width: calc(var(--n) * 56px);
  }

  .thumb {
    position: absolute;
    top: 2px;
    bottom: 2px;
    left: 2px;
    width: calc((100% - 4px) / var(--n));
    transform: translateX(calc(var(--i) * 100%));
    border-radius: 6px;
    background: var(--surface-strong);
    box-shadow:
      inset 0 0 0 1px var(--border-strong),
      inset 0 1px 0 var(--highlight),
      var(--shadow-sm);
    transition: transform var(--t) var(--ease);
  }

  :global([data-theme="light"]) .thumb {
    background: #fff;
  }

  button {
    position: relative;
    z-index: 1;
    padding: 0 10px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 550;
    color: var(--text-2);
    white-space: nowrap;
    transition: color var(--t-fast) var(--ease);
  }

  button:hover {
    color: var(--text);
  }

  button.active {
    color: var(--text);
  }
</style>
