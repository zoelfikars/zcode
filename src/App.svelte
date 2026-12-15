<script lang="ts">
  import { onMount } from 'svelte';
  import Chat from './components/Chat.svelte';
  import ProviderDialog from './components/ProviderDialog.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import { store } from './lib/store.svelte';

  onMount(() => store.init());
</script>

<div class="app">
  <Sidebar />
  <main>
    {#if store.error}
      <div class="err">
        <span>{store.error}</span>
        <button onclick={() => (store.error = '')}>✕</button>
      </div>
    {/if}
    <Chat />
  </main>
</div>

{#if store.showProviders}<ProviderDialog />{/if}
