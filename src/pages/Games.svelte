<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api, errText, type GameStat } from "../lib/api";
  import { when } from "../lib/format";
  import Dialog from "../components/ui/Dialog.svelte";
  import Gamepad2 from "@lucide/svelte/icons/gamepad-2";
  import Clapperboard from "@lucide/svelte/icons/clapperboard";
  import RotateCcw from "@lucide/svelte/icons/rotate-ccw";

  let stats = $state<GameStat[]>([]);
  let loaded = $state(false);
  let forgetting = $state<GameStat | null>(null);

  async function load() {
    try {
      stats = await api.playStats();
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      loaded = true;
    }
  }

  // Fresh numbers when the page opens, then every half minute while it's shown.
  $effect(() => {
    if (!app.visible) return;
    load();
    const t = setInterval(load, 30_000);
    return () => clearInterval(t);
  });

  /** 4500 → "1h 15m"; 300 → "5m"; under a minute → "<1m". */
  function hm(secs: number): string {
    const m = Math.floor(secs / 60);
    if (m < 1) return secs > 0 ? "<1m" : "0m";
    const h = Math.floor(m / 60);
    return h ? `${h}h ${m % 60}m` : `${m}m`;
  }

  const today = $derived(stats.reduce((n, g) => n + g.today, 0));
  const week = $derived(stats.reduce((n, g) => n + g.week, 0));
  const total = $derived(stats.reduce((n, g) => n + g.total, 0));
  const most = $derived(Math.max(1, ...stats.map((g) => g.total)));
  const clipsOf = (name: string) => app.clips.filter((c) => c.game === name).length;

  function showClips(name: string) {
    app.libraryGame = name;
    app.go("library");
  }

  async function forget() {
    if (!forgetting) return;
    try {
      stats = await api.forgetGame(forgetting.name);
    } catch (e) {
      app.flash(errText(e), "error");
    }
    forgetting = null;
  }
</script>

<div class="games">
  <header class="head">
    <div>
      <h1 class="title">Games</h1>
      <p class="caption">Time spent in games on this PC. Counted by Glint, kept on this PC.</p>
    </div>
    {#if app.gaming.game}
      <span class="now"><span class="dot"></span>Playing {app.gaming.game}</span>
    {/if}
  </header>

  {#if stats.length}
    <div class="tiles">
      <div class="tile card"><span class="label">Today</span><span class="value num">{hm(today)}</span></div>
      <div class="tile card"><span class="label">Last 7 days</span><span class="value num">{hm(week)}</span></div>
      <div class="tile card"><span class="label">All time</span><span class="value num">{hm(total)}</span></div>
    </div>

    <ul class="list card">
      {#each stats as g (g.name)}
        {@const clips = clipsOf(g.name)}
        <li class="row">
          <div class="info">
            <div class="line">
              <span class="name">{g.name}</span>
              <span class="total num">{hm(g.total)}</span>
            </div>
            <div class="bar"><span style:width="{(g.total / most) * 100}%"></span></div>
            <span class="sub num">
              {g.today ? `${hm(g.today)} today · ` : ""}{hm(g.week)} this week · last played {when(g.last)}
            </span>
          </div>
          <div class="acts">
            <button class="btn sm" disabled={!clips} onclick={() => showClips(g.name)} title={clips ? "Show this game's clips" : "No clips from this game yet"}>
              <Clapperboard size={14} />{clips} clip{clips === 1 ? "" : "s"}
            </button>
            <button class="icon-btn" title="Reset play time" aria-label="Reset play time" onclick={() => (forgetting = g)}>
              <RotateCcw size={15} />
            </button>
          </div>
        </li>
      {/each}
    </ul>
  {:else if loaded}
    <div class="empty">
      <Gamepad2 size={28} strokeWidth={1.5} />
      <p class="heading">No games yet</p>
      <p class="muted">
        Glint counts the time you spend in games: anything from Steam, Epic, GOG, Xbox or Riot, or that runs full screen.
        Play something and it shows up here.
      </p>
    </div>
  {/if}
</div>

{#if forgetting}
  <Dialog title="Reset play time?" onclose={() => (forgetting = null)}>
    <p>Glint forgets the {hm(forgetting.total)} it counted for <strong>{forgetting.name}</strong>. Its clips are kept.</p>
    {#snippet actions()}
      <button class="btn" onclick={() => (forgetting = null)} data-autofocus>Cancel</button>
      <button class="btn danger" onclick={forget}>Reset</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .games {
    max-width: 960px;
    margin: 0 auto;
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
  }

  .now {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--border);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--success, #3ecf8e);
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 12px;
    margin-top: 24px;
  }

  .tile {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 16px;
  }

  .label {
    font-size: 12px;
    color: var(--text-3);
  }

  .value {
    font-size: 22px;
    font-weight: 700;
  }

  .list {
    margin: 16px 0 0;
    padding: 0;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 20px;
    padding: 14px 16px;
  }

  .row + .row {
    border-top: 1px solid var(--border);
  }

  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .line {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
  }

  .name {
    font-weight: 600;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .total {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-2);
  }

  .bar {
    height: 4px;
    border-radius: 4px;
    background: var(--surface-hover);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--accent);
  }

  .sub {
    font-size: 12px;
    color: var(--text-3);
  }

  .acts {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 96px 24px;
    text-align: center;
    color: var(--text-3);
  }

  .empty .heading {
    margin-top: 8px;
    color: var(--text);
  }

  .empty .muted {
    max-width: 440px;
  }

  @media (max-width: 760px) {
    .tiles {
      grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    }
  }
</style>
