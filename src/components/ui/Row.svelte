<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    label,
    description,
    stacked = false,
    children,
    below,
  }: { label: string; description?: string; stacked?: boolean; children: Snippet; below?: Snippet } = $props();
</script>

<div class="row" class:stacked>
  <div class="top">
    <div class="text">
      <div class="label">{label}</div>
      {#if description}<div class="caption">{description}</div>{/if}
    </div>
    <div class="control">{@render children()}</div>
  </div>
  {#if below}<div class="below">{@render below()}</div>{/if}
</div>

<style>
  .row {
    padding: 14px 16px;
  }

  .row + :global(.row) {
    box-shadow: inset 0 1px 0 var(--hairline);
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 24px;
    min-height: 32px;
  }

  .stacked .top {
    flex-direction: column;
    align-items: stretch;
    gap: 12px;
  }

  .text {
    min-width: 0;
  }

  .label {
    font-weight: 550;
  }

  .caption {
    margin-top: 2px;
  }

  .control {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .below {
    margin-top: 12px;
  }
</style>
