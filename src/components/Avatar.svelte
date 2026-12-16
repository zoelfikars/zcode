<script lang="ts">
  import Icon from './Icon.svelte';

  let { role }: { role: 'user' | 'assistant' } = $props();
</script>

<span class="avatar {role}" title={role === 'user' ? 'You' : 'Assistant'}>
  {#if role === 'user'}You{:else}<Icon name="sparkles" size={13} />{/if}
</span>

<style>
  .avatar { flex: none; width: 26px; height: 26px; border-radius: 50%; display: inline-grid; place-items: center; font-size: 10px; font-weight: 700; margin-top: 2px; }
  .avatar.user { background: var(--panel2); border: 1px solid var(--line2); color: var(--text); }
  .avatar.assistant { background: linear-gradient(135deg, #4f8cff, #9b5cff); color: #fff; }
</style>