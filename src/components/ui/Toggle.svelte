<script lang="ts">
  let {
    checked,
    onchange,
    label,
    disabled = false,
  }: { checked: boolean; onchange: (v: boolean) => void; label: string; disabled?: boolean } = $props();
</script>

<button
  class="toggle"
  class:on={checked}
  role="switch"
  aria-checked={checked}
  aria-label={label}
  {disabled}
  onclick={() => onchange(!checked)}
>
  <span class="knob"></span>
</button>

<style>
  .toggle {
    position: relative;
    flex: none;
    width: 36px;
    height: 20px;
    border-radius: 999px;
    background: var(--surface-strong);
    box-shadow: inset 0 0 0 1px var(--border);
    transition:
      background var(--t) var(--ease),
      box-shadow var(--t) var(--ease);
  }

  .toggle:hover {
    background: color-mix(in srgb, var(--surface-strong) 80%, var(--text-4));
  }

  .toggle.on {
    background: var(--accent);
    box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.1);
  }

  .toggle:disabled {
    opacity: 0.45;
  }

  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: #fff;
    box-shadow:
      0 1px 2px rgba(0, 0, 0, 0.3),
      0 0 0 0.5px rgba(0, 0, 0, 0.08);
    transition: transform var(--t) var(--ease);
  }

  .on .knob {
    transform: translateX(16px);
  }

  .toggle:active .knob {
    width: 19px;
  }

  .on:active .knob {
    transform: translateX(13px);
  }
</style>
