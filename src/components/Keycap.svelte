<script lang="ts">
  import { keycaps } from "../lib/format";

  let { accel, size = "md" }: { accel: string; size?: "sm" | "md" | "lg" } = $props();
  const caps = $derived(keycaps(accel));
</script>

<span class="keys {size}">
  {#each caps as k, i (i)}
    <kbd class="kbd">{k}</kbd>
  {/each}
</span>

<style>
  .keys {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .sm .kbd {
    min-width: 20px;
    height: 20px;
    padding: 0 5px;
    font-size: 11px;
  }

  .lg .kbd {
    min-width: 32px;
    height: 32px;
    padding: 0 10px;
    font-size: 13px;
    border-radius: 8px;
  }
</style>
