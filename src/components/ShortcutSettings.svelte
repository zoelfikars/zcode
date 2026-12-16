<script lang="ts">
  import { ACTIONS, combo, shortcuts } from '../lib/shortcuts.svelte';

  function record(e: KeyboardEvent, id: string) {
    if (shortcuts.recording !== id) return;
    e.preventDefault();
    e.stopPropagation();
    const pressed = e.key === 'Escape' || e.key === 'Backspace' ? e.key : combo(e);
    if (!pressed) return;
    if (pressed !== 'Escape') shortcuts.set(id, pressed === 'Backspace' ? '' : pressed);
    shortcuts.recording = '';
  }
  $effect(() => () => (shortcuts.recording = ''));
</script>

<h3 class="first">Keyboard shortcuts</h3>
<p class="muted">Click a shortcut, then press the new keys (with Ctrl or Alt). Backspace removes it, Esc cancels.</p>
<div class="tlist">
  {#each ACTIONS as a (a.id)}
    <div class="trow skrow">
      <span>{a.label}</span>
      <button class="skey" class:rec={shortcuts.recording === a.id} onclick={() => (shortcuts.recording = a.id)}
        onkeydown={(e) => record(e, a.id)} onblur={() => shortcuts.recording === a.id && (shortcuts.recording = '')}>
        {shortcuts.recording === a.id ? 'Press keys…' : shortcuts.keys[a.id] || 'None'}
      </button>
    </div>
  {/each}
</div>
<button onclick={() => shortcuts.reset()}>Reset to defaults</button>
