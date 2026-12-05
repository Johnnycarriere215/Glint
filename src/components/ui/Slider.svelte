<script lang="ts">
  let {
    value,
    min = 0,
    max = 1,
    step = 0.01,
    label,
    disabled = false,
    format = (v: number) => String(v),
    oninput,
    onchange,
  }: {
    value: number;
    min?: number;
    max?: number;
    step?: number;
    label: string;
    disabled?: boolean;
    format?: (v: number) => string;
    oninput?: (v: number) => void;
    onchange: (v: number) => void;
  } = $props();

  // Local value while dragging; follows the prop otherwise.
  let local = $derived(value);
  const pct = $derived(((local - min) / (max - min)) * 100);
</script>

<div class="slider" class:disabled>
  <input
    type="range"
    {min}
    {max}
    {step}
    {disabled}
    aria-label={label}
    value={local}
    style:--p="{pct}%"
    oninput={(e) => {
      local = Number(e.currentTarget.value);
      oninput?.(local);
    }}
    onchange={(e) => onchange(Number(e.currentTarget.value))}
  />
  <span class="val num">{format(local)}</span>
</div>

<style>
  .slider {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 220px;
  }

  .disabled {
    opacity: 0.45;
  }

  .val {
    width: 40px;
    text-align: right;
    font-size: 12px;
    color: var(--text-2);
  }

  input {
    flex: 1;
    appearance: none;
    height: 20px;
    margin: 0;
    background: transparent;
  }

  input::-webkit-slider-runnable-track {
    height: 4px;
    border-radius: 999px;
    background: linear-gradient(to right, var(--accent) var(--p), var(--surface-strong) var(--p));
  }

  input::-webkit-slider-thumb {
    appearance: none;
    width: 16px;
    height: 16px;
    margin-top: -6px;
    border-radius: 50%;
    background: #fff;
    box-shadow:
      0 1px 3px rgba(0, 0, 0, 0.35),
      0 0 0 0.5px rgba(0, 0, 0, 0.1);
    transition: transform var(--t-fast) var(--ease);
  }

  input:active::-webkit-slider-thumb {
    transform: scale(1.12);
  }

  input:focus-visible {
    outline: none;
  }

  input:focus-visible::-webkit-slider-thumb {
    box-shadow:
      0 1px 3px rgba(0, 0, 0, 0.35),
      0 0 0 3px var(--accent-line);
  }
</style>
