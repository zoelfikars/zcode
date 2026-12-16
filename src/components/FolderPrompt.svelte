<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (store.folderPrompt = false)} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={() => (store.folderPrompt = false)}>
  <div class="dialog alert" role="alertdialog" aria-labelledby="fp-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <div class="aicon"><Icon name="folder" size={22} /></div>
    <h2 id="fp-t">Choose a project folder first</h2>
    <p class="muted">Project sessions work inside a folder: the model reads its files and instruction files (AGENTS.md / CLAUDE.md). Pick one to send your message. Use a Chat instead if you only want to talk.</p>
    <div class="arow">
      <button onclick={() => (store.folderPrompt = false)}>Cancel</button>
      <!-- svelte-ignore a11y_autofocus -->
      <button class="primary" autofocus onclick={() => store.confirmFolderPrompt()}>Choose folder…</button>
    </div>
  </div>
</div>
