<script lang="ts">
  import type { Component, Snippet } from "svelte";

  let { title, icon: Icon, id, children }: { title: string; icon: Component<{ size?: number }>; id: string; children: Snippet } = $props();
</script>

<section class="section" {id}>
  <h2 class="heading"><span class="ic"><Icon size={15} /></span>{title}</h2>
  <div class="card">{@render children()}</div>
</section>

<style>
  .section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    scroll-margin-top: 16px;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-left: 4px;
  }

  .ic {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 7px;
    color: var(--accent);
    background: var(--accent-soft);
  }
</style>
