<script lang="ts">
  import type { RecState } from "../lib/api";

  let { state, size = 8 }: { state: RecState | undefined; size?: number } = $props();
</script>

<span class="dot {state ?? 'starting'}" style:--s="{size}px" aria-hidden="true"></span>

<style>
  .dot {
    position: relative;
    display: inline-block;
    flex: none;
    width: var(--s);
    height: var(--s);
    border-radius: 50%;
    background: var(--text-3);
  }

  .dot::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: 50%;
    background: inherit;
    opacity: 0;
  }

  .recording {
    background: var(--rec);
  }

  .recording::after {
    animation: pulse 1.8s cubic-bezier(0.22, 1, 0.36, 1) infinite;
  }

  .starting {
    background: var(--accent);
    animation: breathe 1.2s ease-in-out infinite alternate;
  }

  .paused {
    background: var(--warning);
  }

  .error {
    background: var(--danger);
  }

  @keyframes pulse {
    0% {
      transform: scale(1);
      opacity: 0.55;
    }
    70%,
    100% {
      transform: scale(2.6);
      opacity: 0;
    }
  }

  @keyframes breathe {
    from {
      opacity: 0.35;
    }
    to {
      opacity: 1;
    }
  }
</style>
