<script lang="ts">
  import { onMount } from 'svelte';
  import Chat from './components/Chat.svelte';
  import FolderPrompt from './components/FolderPrompt.svelte';
  import Panel from './components/Panel.svelte';
  import CommandsDialog from './components/CommandsDialog.svelte';
  import SkillsDialog from './components/SkillsDialog.svelte';
  import { savePasted, saveTexts } from './lib/drafts';
  import { browser } from './lib/browser.svelte';
  import { shortcuts } from './lib/shortcuts.svelte';
  import RewindDialog from './components/RewindDialog.svelte';
  import SettingsDialog from './components/SettingsDialog.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Titlebar from './components/Titlebar.svelte';
  import { store } from './lib/store.svelte';

  onMount(() => store.init());

  browser.listen();

  // Draft disimpan begitu berubah, supaya selamat walau aplikasi ditutup.
  $effect(() => saveTexts(store.inputs));
  $effect(() => {
    const pasted = store.pastedDrafts;
    if (store.draftsLoaded) void savePasted(pasted);
  });
</script>

<svelte:window
  onkeydowncapture={(e) => shortcuts.handle(e)}
  ondragover={(e) => e.dataTransfer?.types.includes('Files') && e.preventDefault()}
  ondrop={(e) => e.dataTransfer?.types.includes('Files') && e.preventDefault()} />

<div class="shell">
  <Sidebar />
  <div class="right">
    <Titlebar />
    <div class="app">
      <main>
      {#if store.error}
        <div class="toast">
          <span>{store.error}</span>
          <button onclick={() => (store.error = '')}>✕</button>
        </div>
      {/if}
      <Chat />
      </main>
      <Panel />
    </div>
  </div>
</div>

{#if store.showSettings}<SettingsDialog />{/if}
{#if store.folderPrompt}<FolderPrompt />{/if}
<RewindDialog />
{#if store.commandsDialog}<CommandsDialog />{/if}
{#if store.showSkills}<SkillsDialog />{/if}
