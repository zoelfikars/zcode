<script lang="ts">
  import { onMount } from 'svelte';
  import Chat from './components/Chat.svelte';
  import FolderPrompt from './components/FolderPrompt.svelte';
  import Panel from './components/Panel.svelte';
  import CommandsDialog from './components/CommandsDialog.svelte';
  import RewindDialog from './components/RewindDialog.svelte';
  import SettingsDialog from './components/SettingsDialog.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Titlebar from './components/Titlebar.svelte';
  import { store } from './lib/store.svelte';

  onMount(() => store.init());
</script>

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
