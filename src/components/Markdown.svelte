<script lang="ts">
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { renderMarkdown } from '../lib/markdown';

  let { text, streaming = false }: { text: string; streaming?: boolean } = $props();
  let html = $state('');
  let raf = 0;

  // Saat streaming, render maksimal sekali per frame supaya CPU tetap kecil.
  $effect(() => {
    const t = text;
    if (!streaming) {
      html = renderMarkdown(t);
      return;
    }
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      html = renderMarkdown(text);
    });
  });

  function onclick(e: MouseEvent) {
    const el = e.target as HTMLElement;
    const copy = el.closest('button.copy');
    if (copy) {
      const code = copy.closest('pre')?.querySelector('code')?.textContent ?? '';
      navigator.clipboard.writeText(code);
      copy.textContent = 'Copied';
      setTimeout(() => (copy.textContent = 'Copy'), 1200);
      return;
    }
    const a = el.closest('a');
    if (a) {
      e.preventDefault();
      const href = a.getAttribute('href');
      if (href && /^https?:/i.test(href)) openUrl(href);
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="md" {onclick}>{@html html}</div>
