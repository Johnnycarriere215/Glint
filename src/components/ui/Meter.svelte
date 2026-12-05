<script lang="ts">
  // Peak level (linear 0..1) shown on a −60..0 dBFS scale.
  let { level, muted = false }: { level: number; muted?: boolean } = $props();
  const db = $derived(level > 0 ? 20 * Math.log10(level) : -100);
  const fill = $derived(muted ? 0 : Math.max(0, Math.min(1, (db + 60) / 60)));
</script>

<div class="meter" aria-hidden="true">
  <div class="bar" class:hot={db > -3} style:transform="scaleX({fill})"></div>
</div>

<style>
  .meter {
    position: relative;
    height: 4px;
    width: 100%;
    border-radius: 999px;
    background: var(--surface-strong);
    overflow: hidden;
  }

  .bar {
    position: absolute;
    inset: 0;
    transform-origin: left;
    border-radius: inherit;
    background: linear-gradient(to right, var(--success), color-mix(in oklab, var(--success) 60%, var(--warning)));
    transition: transform 60ms linear;
  }

  .bar.hot {
    background: linear-gradient(to right, var(--success), var(--warning) 80%, var(--danger));
  }
</style>
