<script lang="ts">
  let { text, live = false }: { text: string; live?: boolean } = $props();
</script>

<details class="think">
  <summary>{#if live}<span class="spin"></span> Thinking…{:else}Thought process{/if}</summary>
  <div class="thought">{text.trim()}</div>
</details>
