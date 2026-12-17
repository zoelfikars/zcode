<script lang="ts">
  let { text, live = false }: { text: string; live?: boolean } = $props();
  let open = $state(false);
  // Isi hanya dirender saat dibuka, dipecah per baris agar browser bisa skip yang offscreen.
  const parts = $derived(open ? text.trim().split("\n") : []);
</script>

<details class="think" ontoggle={(e) => (open = e.currentTarget.open)}>
  <summary>{#if live}<span class="spin"></span> Thinking…{:else}Thought process{/if}</summary>
  {#if open}<div class="thought">{#each parts as p}<p>{p || " "}</p>{/each}</div>{/if}
</details>
