<script lang="ts">
  import type { PlanItem } from '../lib/blocks';
  import Icon from './Icon.svelte';

  let { title, items, live = false }: { title: string; items: PlanItem[]; live?: boolean } = $props();
</script>

<div class="plan">
  {#if title}<b>{title}</b>{/if}
  <ul>
    {#each items as item}
      <li class={item.status}>
        <span class="pmark">
          {#if item.status === 'completed'}<Icon name="check" size={11} />
          {:else if item.status === 'in_progress' && live}<span class="spin"></span>{/if}
        </span>
        {item.content}
      </li>
    {/each}
  </ul>
</div>
